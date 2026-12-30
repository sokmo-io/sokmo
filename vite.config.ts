import inertia from '@inertiajs/vite';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import laravel from 'laravel-vite-plugin';
import { defineConfig, lazyPlugins } from 'vite-plus';

// Not the panel's frontend: Rust crates (their test fixtures are signed byte for byte), the
// marketing site, server templates, design files and docs. `vp check` covers resources/ and config.
const outsideFrontend = ['crates/**', 'site/**', 'ops/**', 'design/**', 'docs/**'];

export default defineConfig(({ isSsrBuild }) => ({
    lint: {
        ignorePatterns: [...outsideFrontend, 'public/**', 'bootstrap/ssr/**', 'storage/**', 'target/**'],
        options: { denyWarnings: true, typeAware: true, typeCheck: true },
        plugins: ['oxc', 'typescript', 'unicorn', 'react', 'import'],
        rules: {
            // A hook after an early return stops the page when that return no longer happens.
            'react/rules-of-hooks': 'error',
            'import/no-cycle': 'error',
            // Some effects deliberately run only on opening a page. See docs/research/hook-dependencies.md.
            'react/exhaustive-deps': 'off',
            'react/globals': 'off',
            'react/immutability': 'error',
            'react/jsx-key': 'error',
            'react/purity': 'off',
            'react/refs': 'off',
            'react/set-state-in-effect': 'off',
            'react/use-memo': 'error',
        },
    },
    fmt: {
        printWidth: 120,
        tabWidth: 4,
        singleQuote: true,
        ignorePatterns: [...outsideFrontend, 'target/**', '**/*.md', 'resources/views/**'],
    },
    plugins: lazyPlugins(() => [
        laravel({
            // The public status page has its own small files, so visitors load nothing of the panel.
            input: ['resources/js/app.tsx', 'resources/js/status-page.ts', 'resources/css/status-page.css'],
            refresh: ['resources/views/**'],
            detectTls: false,
        }),
        inertia(),
        react(),
        tailwindcss(),
    ]),
    ssr: isSsrBuild ? { noExternal: true } : undefined,
    server: {
        host: 'localhost',
        watch: { ignored: ['**/storage/**', '**/target/**'] },
    },
}));
