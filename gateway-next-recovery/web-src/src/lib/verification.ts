import type { VerificationCheck, VerificationState, VerificationStatus } from './types';
export const MAX_VERIFICATION_MODELS = 20;
export function parseModels(text: string): string[] { return [...new Set(text.split(/[\n,，]/).map(model => model.trim()).filter(Boolean))]; }
export function validVerificationSelection(selected: string[], models: string[]): boolean {
  return selected.length > 0 && selected.length <= MAX_VERIFICATION_MODELS && new Set(selected).size === selected.length && selected.every(model => models.includes(model));
}
export function modelCheck(state: VerificationState | undefined, model: string): VerificationCheck | undefined {
  return state?.checks.find(check => check.model === model);
}
export function modelStatus(state: VerificationState | undefined, model: string): VerificationStatus | 'unverified' {
  const check = modelCheck(state, model);
  return check ? check.revision === state?.revision ? check.status : 'stale' : 'unverified';
}
