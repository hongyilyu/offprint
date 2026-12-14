import '../css/app.css';
import '@fontsource/old-standard-tt/latin-400-italic.css';
import '@fontsource-variable/hanken-grotesk/wght.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { applyStoredAccent } from './accent';
import { createApp } from './root';
import { leaveNothingBehind } from './starting-over';

applyStoredAccent();

const container = document.getElementById('app');

if (container) {
    const root = createRoot(container);
    root.render(<StrictMode>{createApp()}</StrictMode>);
    // Unmounting takes the page's dialogs and typed fields with it, at once.
    leaveNothingBehind(() => root.unmount());
}
