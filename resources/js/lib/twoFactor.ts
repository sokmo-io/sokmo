import type { TwoFactorState } from '@/types/pages';

/** After a new password from the panel's server (`sokmo-rescue --second-factor`). */
export const REMOVED = 'Your passkeys and authenticator app were removed. Set up one of them again.';

/** The end of each setup that this tab saw. Going back in the browser brings old seconds, which must not count again. */
const ends = new Map<string, number>();

export function setupEnd({ secret, setup_seconds_left }: TwoFactorState): number {
    if (!secret || setup_seconds_left === undefined) return Infinity;
    const end = ends.get(secret) ?? Date.now() + setup_seconds_left * 1000;
    ends.set(secret, end);
    return end;
}

/** "JBSW Y3DP EHPK 3PXP": easier to read out and type. */
export function groupSecret(secret: string): string {
    return secret.replace(/\s+/g, '').replace(/(.{4})(?=.)/g, '$1 ');
}

/**
 * The QR code as an <img>: an SVG loaded as an image runs no scripts and
 * reaches nothing else on the page, so the server's markup never becomes DOM.
 */
export function qrSource(svg: string | null | undefined): string | null {
    const trimmed = svg?.trim();
    return trimmed?.startsWith('<svg') ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(trimmed)}` : null;
}

export function downloadCodes(text: string) {
    const blob = new Blob(
        [`Sokmo recovery codes\n${window.location.host}\n\n${text}\n\nEach code works once after your password.\n`],
        { type: 'text/plain' },
    );
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = 'sokmo-recovery-codes.txt';
    document.body.append(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}
