import '../css/app.css';
import '@fontsource/old-standard-tt/latin-400-italic.css';
import '@fontsource-variable/hanken-grotesk/wght.css';
import { createInertiaApp } from '@inertiajs/react';
import type { ComponentType } from 'react';

import { applyStoredAccent } from './accent';
import type { Library } from './library';

declare module '@inertiajs/core' {
    export interface InertiaConfig {
        sharedPageProps: { user: { email: string } | null; library?: Library };
    }
}

applyStoredAccent();

// Every page is in the one bundle, so a tab left open across a release never asks for a chunk that is gone.
const pages = import.meta.glob<{ default: ComponentType }>('./pages/*.tsx', { eager: true });

void createInertiaApp({
    resolve: (name) => pages[`./pages/${name}.tsx`],
    strictMode: true,
    serverHead: true,
    // The page's policy refuses the inline style the bar would bring, so its rules are in app.css.
    progress: { includeCSS: false },
});
