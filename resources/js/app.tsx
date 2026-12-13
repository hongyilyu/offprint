import '../css/app.css';
import '@fontsource/old-standard-tt/latin-400-italic.css';
import '@fontsource-variable/hanken-grotesk/wght.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { applyStoredAccent } from './accent';
import { createApp } from './root';
import { reloadWhenRestored } from './starting-over';

applyStoredAccent();
reloadWhenRestored();

const root = document.getElementById('app');

if (root) createRoot(root).render(<StrictMode>{createApp()}</StrictMode>);
