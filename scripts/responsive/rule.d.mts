import type { LookFact } from './look.mjs';

export function broken(
    facts: (LookFact & { page: string; state: string; view: string })[],
): { fact: string; value: string; wanted: string; component: string; example: string; pages: string[] }[];
