import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, lazyPlugins, loadEnv, type Plugin } from 'vite-plus';

// The Rust server serves dist/reader/ under /vendor/reader/, and answers /app and every page under it with
// dist/shell/index.html, which therefore stays out of the served directory.
const base = '/vendor/';

// In development, Vite serves the reader and forwards everything else to the Rust server, on the port
// src/config/server.rs picks: SERVER_PORT, else PORT, else 8000.
const { SERVER_PORT, PORT } = loadEnv('development', process.cwd(), ['SERVER_PORT', 'PORT']);
const toServer = { target: `http://127.0.0.1:${SERVER_PORT || PORT || '8000'}` };

export default defineConfig({
    base,
    lint: {
        ignorePatterns: ['dist/**', 'public/**', 'storage/**', 'target/**'],
        options: { denyWarnings: true, typeAware: true, typeCheck: true },
    },
    fmt: {
        printWidth: 120,
        tabWidth: 4,
        singleQuote: true,
        ignorePatterns: ['**/*.md', 'dist/**'],
    },
    publicDir: false,
    plugins: lazyPlugins(() => [react(), tailwindcss(), readerPages(), shellApart()]),
    // The page's policy has no `data:` source for fonts or images, so nothing is inlined.
    build: { outDir: 'dist', assetsDir: 'reader/assets', assetsInlineLimit: 0 },
    test: {
        include: ['resources/js/**/*.test.{ts,tsx}'],
        environment: 'jsdom',
        setupFiles: ['resources/js/testing/setup.ts'],
    },
    server: {
        host: '127.0.0.1',
        strictPort: true,
        proxy: {
            '^/$': toServer,
            '/web-api': toServer,
            '/reader': toServer,
            '/accounts': toServer,
            '/up': toServer,
        },
        // The app writes to storage/ and Cargo to target/: neither is a change to the frontend.
        watch: { ignored: ['**/storage/**', '**/target/**', '**/dist/**'] },
    },
});

/** Serve index.html for /app and every page under it in development, as the Rust server does in production. */
function readerPages(): Plugin {
    return {
        name: 'offprint:reader-pages',
        configureServer(devServer) {
            devServer.middlewares.use((request, _response, next) => {
                if (request.url && /^\/app(?:[/?#]|$)/.test(request.url)) {
                    request.url = base;
                }
                next();
            });
        },
    };
}

/** Write the HTML shell to dist/shell/, beside the served assets rather than among them. */
function shellApart(): Plugin {
    return {
        name: 'offprint:shell-apart',
        enforce: 'post',
        generateBundle(_options, bundle) {
            const shell = bundle['index.html'];
            if (shell) shell.fileName = 'shell/index.html';
        },
    };
}
