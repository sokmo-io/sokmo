import { usePage } from '@inertiajs/react';

import type { FlashMessages } from '@/types/shared';

function pick(value: unknown): string | null {
    return typeof value === 'string' && value !== '' ? value : null;
}

function pickList(value: unknown): string[] | null {
    if (!Array.isArray(value)) {
        return null;
    }
    const list = value.filter((item): item is string => typeof item === 'string' && item !== '');
    return list.length > 0 ? list : null;
}

export interface Flash {
    success: string | null;
    error: string | null;
    token: string | null;
    recovery_codes: string[] | null;
    secret: string | null;
}

/**
 * Flash messages for this visit. `inertia::flash(..)` puts them in the page's
 * `flash` field; a shared `flash` prop is read too, so either backend style works.
 */
export function useFlash(): Flash {
    const page = usePage();
    const fromPage: FlashMessages = page.flash ?? {};
    const fromProps: FlashMessages = page.props.flash ?? {};

    return {
        success: pick(fromPage.success) ?? pick(fromProps.success),
        error: pick(fromPage.error) ?? pick(fromProps.error),
        token: pick(fromPage.token) ?? pick(fromProps.token),
        recovery_codes: pickList(fromPage.recovery_codes) ?? pickList(fromProps.recovery_codes),
        secret: pick(fromPage.secret) ?? pick(fromProps.secret),
    };
}
