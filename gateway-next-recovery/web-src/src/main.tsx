import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { App } from './App';
import { queryClient } from './lib/queries';
import { PreferencesProvider } from './components/Preferences';
import { AuthProvider } from './components/Auth';
import { ErrorBoundary } from './components/ErrorBoundary';
import './styles/tokens.css';
import './styles/base.css';
import './styles/layout.css';
import './styles/features.css';

createRoot(document.getElementById('root')!).render(
  <StrictMode><ErrorBoundary><PreferencesProvider><QueryClientProvider client={queryClient}><AuthProvider><App /></AuthProvider></QueryClientProvider></PreferencesProvider></ErrorBoundary></StrictMode>,
);
