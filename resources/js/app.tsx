import '../css/app.css';
import '@fontsource/old-standard-tt/latin-400-italic.css';
import '@fontsource-variable/hanken-grotesk/wght.css';
import { createInertiaApp, http, router } from '@inertiajs/react';
import type { ComponentType } from 'react';

import { applyStoredAccent } from './accent';
import type { AppPassword } from './types';

declare module '@inertiajs/core' {
    export interface InertiaConfig {
        sharedPageProps: {
            user: { id: number; email: string } | null;
            app_passwords?: AppPassword[];
        };
    }
}

applyStoredAccent();

// A browser's tabs share one session, so each request names the account its tab is showing. A visit that
// replaces the history entry fires success but not navigate, and a tab's first page, the reload after a 409 and
// Back fire navigate but not success, so both events record it.
let account: string | undefined;
for (const drawn of ['navigate', 'success'] as const) {
    router.on(drawn, (event) => {
        account = event.detail.page.props.user?.id.toString();
    });
}
http.onRequest((config) => {
    if (account) config.headers = { ...config.headers, 'X-Offprint-Account': account };
    return config;
});

// Every page is in the one bundle, so a tab left open across a release never asks for a chunk that is gone.
const pages = import.meta.glob<{ default: ComponentType }>('./pages/*.tsx', { eager: true });

void createInertiaApp({
    resolve: (name) => pages[`./pages/${name}.tsx`],
    strictMode: true,
    serverHead: true,
    // The page's policy refuses the inline style the bar would bring, so its rules are in app.css.
    progress: { includeCSS: false },
});
