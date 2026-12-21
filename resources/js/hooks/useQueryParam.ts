import { usePage } from '@inertiajs/react';

/** Reads a query parameter from the current Inertia URL (safe during SSR). */
export function useQueryParam(name: string): string | null {
    const { url } = usePage();
    return new URL(url, 'http://localhost').searchParams.get(name);
}
