import { Component, type ErrorInfo, type ReactNode } from 'react';
import { readPreferences } from '../lib/preferences';
import { translate } from '../i18n';
export class ErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  componentDidCatch(_error: Error, _info: ErrorInfo) { /* Do not log potentially sensitive component state. */ }
  render() {
    if (!this.state.failed) return this.props.children;
    const { language } = readPreferences();
    return <div className="fatal" role="alert"><h1>{translate(language, 'fatalTitle')}</h1><p>{translate(language, 'fatalDesc')}</p>
      <button className="button button-primary" onClick={() => location.reload()}>{translate(language, 'reload')}</button></div>;
  }
}
