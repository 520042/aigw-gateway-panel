//! DeepSeekHashV1 proof-of-work.
//!
//! The algorithm is DeepSeek's own and cannot be replaced by standard SHA3.
//! The solver is the WebAssembly module shipped in the reference project
//! (`aigw2/crates/aigw-relay/src/deepseek_sha3.wasm`, itself from Chat2API's
//! reverse engineering). It is copied verbatim here; its bytecode is not
//! independently auditable, so this module treats it as a fixed, imported
//! artifact — the same trust boundary as any pinned third-party dependency.
//!
//! wasmi interprets (does not JIT) the module. A solve is pure CPU and takes
//! seconds, so callers MUST run [`pow_header`] inside `spawn_blocking`.

use serde_json::{json, Value};
use wasmi::core::F64;
use wasmi::{Engine, Linker, Module, Store};

static WASM_BYTES: &[u8] = include_bytes!("deepseek_sha3.wasm");
static WASM: std::sync::OnceLock<Result<(Engine, Module), String>> = std::sync::OnceLock::new();

fn wasm() -> Result<&'static (Engine, Module), String> {
    let slot = WASM.get_or_init(|| {
        let engine = Engine::default();
        let module = Module::new(&engine, &mut &WASM_BYTES[..])
            .map_err(|error| format!("wasm compile failed: {error}"))?;
        Ok((engine, module))
    });
    slot.as_ref().map_err(|error| error.clone())
}

fn solve(challenge: &str, prefix: &str, difficulty: f64) -> Result<f64, String> {
    let (engine, module) = wasm()?;
    let mut store = Store::new(engine, ());
    let linker = Linker::new(engine);
    let instance = linker
        .instantiate(&mut store, module)
        .map_err(|error| format!("wasm instantiate failed: {error}"))?
        .start(&mut store)
        .map_err(|error| format!("wasm start failed: {error}"))?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or_else(|| "wasm has no memory export".to_owned())?;
    let malloc = instance
        .get_typed_func::<(i32, i32), i32>(&mut store, "__wbindgen_export_0")
        .map_err(|error| format!("wasm has no allocator: {error}"))?;
    let stack = instance
        .get_typed_func::<i32, i32>(&mut store, "__wbindgen_add_to_stack_pointer")
        .map_err(|error| format!("wasm has no stack pointer: {error}"))?;
    let solve = instance
        .get_typed_func::<(i32, i32, i32, i32, i32, F64), ()>(&mut store, "wasm_solve")
        .map_err(|error| format!("wasm has no solver: {error}"))?;

    let challenge_ptr = malloc
        .call(&mut store, (challenge.len() as i32, 1))
        .map_err(|error| format!("wasm alloc failed: {error}"))? as u32;
    memory
        .write(&mut store, challenge_ptr as usize, challenge.as_bytes())
        .map_err(|error| format!("wasm memory write failed: {error}"))?;
    let prefix_ptr = malloc
        .call(&mut store, (prefix.len() as i32, 1))
        .map_err(|error| format!("wasm alloc failed: {error}"))? as u32;
    memory
        .write(&mut store, prefix_ptr as usize, prefix.as_bytes())
        .map_err(|error| format!("wasm memory write failed: {error}"))?;

    let return_ptr = stack
        .call(&mut store, -16)
        .map_err(|error| format!("wasm stack failed: {error}"))? as u32;
    solve
        .call(
            &mut store,
            (
                return_ptr as i32,
                challenge_ptr as i32,
                challenge.len() as i32,
                prefix_ptr as i32,
                prefix.len() as i32,
                F64::from(difficulty),
            ),
        )
        .map_err(|error| format!("wasm solve failed: {error}"))?;
    let mut buffer = [0u8; 16];
    memory
        .read(&store, return_ptr as usize, &mut buffer)
        .map_err(|error| format!("wasm memory read failed: {error}"))?;
    let _ = stack.call(&mut store, 16);
    let status = i32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
    let answer = f64::from_le_bytes([
        buffer[8], buffer[9], buffer[10], buffer[11], buffer[12], buffer[13], buffer[14],
        buffer[15],
    ]);
    if status == 0 {
        return Err("POW_UNSOLVED".to_owned());
    }
    Ok(answer)
}

fn field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

/// Build the `X-Ds-Pow-Response` header value from a challenge envelope.
pub fn pow_header(challenge: &Value) -> Result<String, String> {
    let algorithm = field(challenge, "algorithm");
    if algorithm != "DeepSeekHashV1" {
        return Err("POW_ALGORITHM_UNSUPPORTED".to_owned());
    }
    let secret = field(challenge, "challenge");
    let salt = field(challenge, "salt");
    let signature = field(challenge, "signature");
    let target_path = field(challenge, "target_path");
    let expire_at = challenge
        .get("expire_at")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let difficulty = challenge
        .get("difficulty")
        .and_then(Value::as_f64)
        .unwrap_or(144_000.0);
    if secret.is_empty() || salt.is_empty() || signature.is_empty() {
        return Err("POW_CHALLENGE_INVALID".to_owned());
    }
    let prefix = format!("{salt}_{expire_at}_");
    let answer = solve(&secret, &prefix, difficulty)?;
    // An integral answer must be serialized as an integer. `69573.0` is
    // rejected by the upstream as INVALID_POW_RESPONSE (code 40301).
    let answer_value = if answer.fract() == 0.0 {
        json!(answer as i64)
    } else {
        json!(answer)
    };
    Ok(json!({
        "algorithm": algorithm,
        "challenge": secret,
        "salt": salt,
        "signature": signature,
        "target_path": target_path,
        "answer": answer_value,
    })
    .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_solver_module_compiles() {
        // The full solve is only meaningful for a real, live challenge; a
        // synthetic one spins to the iteration cap. This proves the embedded
        // artifact is a loadable wasm module, not a corrupt or missing file.
        assert!(wasm().is_ok());
    }

    #[test]
    fn malformed_challenges_fail_before_any_solve() {
        assert_eq!(
            pow_header(&json!({"algorithm": "Other"})),
            Err("POW_ALGORITHM_UNSUPPORTED".to_owned())
        );
        assert_eq!(
            pow_header(&json!({"algorithm": "DeepSeekHashV1", "challenge": "c"})),
            Err("POW_CHALLENGE_INVALID".to_owned())
        );
    }
}
