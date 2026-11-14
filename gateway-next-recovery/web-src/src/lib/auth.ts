const sessionKey = 'gateway.console.admin';
let token = '';
try { token = window.sessionStorage.getItem(sessionKey) ?? ''; } catch { /* In-memory fallback. */ }
const listeners = new Set<() => void>();
export function adminToken(): string { return token; }
export function setAdminToken(value: string): void {
  token = value.trim();
  try {
    if (token) window.sessionStorage.setItem(sessionKey, token);
    else window.sessionStorage.removeItem(sessionKey);
  } catch { /* Never fall back to localStorage for credentials. */ }
}
export function onAuthRequired(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export function notifyAuthRequired(): void { listeners.forEach(listener => listener()); }
