import { usePage } from '@inertiajs/react';

/** Reads a query parameter from the current Inertia URL (safe during SSR). */
export function useQueryParam(name: string): string | null {
    const { url } = usePage();
    const query = url.includes('?') ? url.slice(url.indexOf('?') + 1) : '';
    return new URLSearchParams(query).get(name);
}
