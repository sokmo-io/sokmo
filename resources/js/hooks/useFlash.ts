import { usePage } from '@inertiajs/react';

import type { FlashMessages, NewInvitation } from '@/types/shared';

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
    invitation: NewInvitation | null;
}

export function useFlash(): Flash {
    const flash: FlashMessages = usePage().flash ?? {};
    return {
        success: pick(flash.success),
        error: pick(flash.error),
        token: pick(flash.token),
        recovery_codes: pickList(flash.recovery_codes),
        secret: pick(flash.secret),
        invitation: flash.invitation?.link ? flash.invitation : null,
    };
}
