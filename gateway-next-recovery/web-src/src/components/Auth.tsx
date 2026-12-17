import { createContext, useCallback, useContext, useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ArrowRightLeft, KeyRound, LockKeyhole } from 'lucide-react';
import { adminToken, onAuthRequired, setAdminToken } from '../lib/auth';
import { api, ApiError } from '../lib/api';
import { queryKeys } from '../lib/queries';
import { usePreferences } from './Preferences';
import { PreferenceControls } from './PreferenceControls';
import { ErrorNotice, Field } from './UI';

interface AuthContextValue { logout: () => void }
const AuthContext = createContext<AuthContextValue | null>(null);
export function AuthProvider({ children }: { children: ReactNode }) {
  const client = useQueryClient();
  const [authenticated, setAuthenticated] = useState(false);
  const [busy, setBusy] = useState(() => Boolean(adminToken()));
  const [error, setError] = useState<unknown>(null);
  const validation = useRef<AbortController | null>(null);
  const clearCache = useCallback(() => {
    // Do not reset/invalidate active queries: that would refetch while signed out.
    void client.cancelQueries();
    client.clear(); // Includes mutation state; mutations are never resumed or replayed.
  }, [client]);
  const disconnect = useCallback((reason: unknown = null) => {
    validation.current?.abort(); validation.current = null;
    setAdminToken('');
    setAuthenticated(false); setBusy(false); setError(reason);
    clearCache();
  }, [clearCache]);
  const connect = useCallback(async (value: string) => {
    if (!value.trim()) return;
    validation.current?.abort();
    const controller = new AbortController(); validation.current = controller;
    setAuthenticated(false); setBusy(true); setError(null);
    clearCache();
    setAdminToken(value);
    try {
      const health = await api.health(controller.signal);
      if (controller.signal.aborted) return;
      client.setQueryData(queryKeys.health, health);
      setAuthenticated(true);
    } catch (failure) {
      if (controller.signal.aborted) return;
      setAdminToken(''); setError(failure); clearCache();
    } finally {
      if (validation.current === controller) { validation.current = null; setBusy(false); }
    }
  }, [client, clearCache]);
  useEffect(() => {
    const unsubscribe = onAuthRequired(() => {
      // Validation reports its own localized failure; an active session fails closed.
      if (!validation.current) disconnect(new ApiError(401, 'ADMIN_AUTH_REQUIRED', '', 'authError'));
    });
    const saved = adminToken();
    if (saved) void connect(saved);
    else clearCache();
    return () => { unsubscribe(); validation.current?.abort(); validation.current = null; };
  }, [connect, disconnect, clearCache]);
  return <AuthContext.Provider value={{ logout: () => disconnect() }}>
    {authenticated ? children : <LoginScreen busy={busy} error={error} connect={connect} />}
  </AuthContext.Provider>;
}
export function useAuth(): AuthContextValue {
  const context = useContext(AuthContext);
  if (!context) throw new Error('AuthProvider missing');
  return context;
}
interface LoginScreenProps { busy: boolean; error: unknown; connect: (value: string) => Promise<void> }
function LoginScreen({ busy, error, connect }: LoginScreenProps) {
  const { t } = usePreferences();
  const [value, setValue] = useState('');
  function submit(event: FormEvent) {
    event.preventDefault();
    if (busy || !value.trim()) return;
    const token = value; setValue('');
    void connect(token);
  }
  return <div className="login-screen">
    <header className="login-header"><div className="brand"><span className="brand-icon"><ArrowRightLeft size={21} /></span><div><strong>gateway<span className="brand-dot">·</span>next</strong><small>{t('console')}</small></div></div><PreferenceControls /></header>
    <main className="login-main"><section className="panel login-card stack" aria-labelledby="login-title">
      <span className="brand-icon"><LockKeyhole size={21} /></span>
      <div><p className="brand-kicker">{t('authRequired')}</p><h1 id="login-title">{t('authTitle')}</h1></div>
      <p className="text-muted">{t('authDesc')}</p>
      <form className="stack" onSubmit={submit} aria-busy={busy}>
        <Field label={t('adminToken')} hint={t('authTokenHint')}><input autoFocus type="password" autoComplete="off" value={value} onChange={event => setValue(event.target.value)} required disabled={busy} /></Field>
        {error != null && <ErrorNotice error={error} />}
        {busy && <p role="status" className="hint">{t('authChecking')}</p>}
        <button className="button button-primary" disabled={busy || !value.trim()}><KeyRound size={16} />{t(busy ? 'working' : 'connect')}</button>
      </form>
    </section></main><footer className="login-footer">{t('footer')}</footer>
  </div>;
}
