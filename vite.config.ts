import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, lazyPlugins, type Plugin } from 'vite-plus';

// The Rust server serves dist/reader/ under /vendor/reader/, and builds every page's document from
// dist/shell/index.html, which therefore stays out of the served directory.
export default defineConfig({
    base: '/vendor/',
    lint: {
        options: { denyWarnings: true, typeAware: true, typeCheck: true },
    },
    fmt: {
        printWidth: 120,
        tabWidth: 4,
        singleQuote: true,
        ignorePatterns: ['**/*.md'],
    },
    publicDir: false,
    plugins: lazyPlugins(() => [react(), tailwindcss(), shellApart()]),
    // The page's policy has no `data:` source for fonts or images, so nothing is inlined.
    build: { outDir: 'dist', assetsDir: 'reader/assets', assetsInlineLimit: 0 },
    test: {
        include: ['resources/js/**/*.test.ts'],
    },
});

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
