import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, lazyPlugins, loadEnv, type Plugin } from 'vite-plus';

// The Rust server embeds dist/ and serves it under /vendor/reader/, and answers /app and every page under it
// with dist/index.html.
const base = '/vendor/reader/';

// In development, Vite serves the reader and forwards everything else to the Rust server on its .env port...
const env = loadEnv('development', process.cwd(), 'SERVER_');
const toServer = { target: `http://127.0.0.1:${env.SERVER_PORT ?? '8000'}`, changeOrigin: false };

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
    plugins: lazyPlugins(() => [react(), tailwindcss(), readerPages()]),
    build: { outDir: 'dist' },
    test: { include: ['resources/js/**/*.test.ts'] },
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
