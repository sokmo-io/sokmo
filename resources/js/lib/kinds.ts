import type { Runtime } from '@/types/models';

/** What a site is: its framework in its language. Each language has one framework that Sokmo runs. */
export const kindName: Record<Runtime, string> = {
    unknown: 'Unknown language',
    php: 'Laravel PHP',
    rust: 'Laravel for Rust',
    go: 'Laravel for Go',
};
