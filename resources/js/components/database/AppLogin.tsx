import { HttpCancelledError, HttpResponseError } from '@inertiajs/core';
import { http, Link } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Check, Copy, Eye } from '@/components/icons';
import { notify } from '@/components/Toast';
import type { AppLogin } from '@/types/pages';

/** How long the window stays open while nobody uses the page. */
export const IDLE_MS = 5 * 60_000;

async function ask(siteId: string, purpose: 'show' | 'copy'): Promise<AppLogin> {
    const response = await http.getClient().request({
        method: 'post',
        url: `/sites/${siteId}/database/login`,
        headers: { Accept: 'application/json' },
        data: { purpose },
    });
    const login = JSON.parse(response.data) as AppLogin;
    if (typeof login?.password !== 'string') throw new Error('Invalid login response');
    return login;
}

function explain(error: unknown) {
    if (error instanceof HttpCancelledError) return;
    const status = error instanceof HttpResponseError ? error.response.status : 0;
    notify(
        'error',
        status === 404
            ? 'Sokmo has no database login for this site yet.'
            : status === 429
              ? 'Too many tries. Wait a minute.'
              : 'Couldn’t read the login. Please try again.',
    );
}

/** Closes the window when nobody has touched the page for a while, and before the browser keeps the page. */
export function useHideWhenIdle(open: boolean, hide: () => void) {
    const latest = useRef(hide);
    latest.current = hide;
    useEffect(() => {
        if (!open) return;
        let last = Date.now();
        // A computer that slept wakes up with a late timer, so a look at the clock comes before the new time.
        const check = () => {
            if (Date.now() - last < IDLE_MS) return false;
            latest.current();
            return true;
        };
        const used = () => {
            if (!check()) last = Date.now();
        };
        const leave = () => latest.current();
        const events = ['pointermove', 'pointerdown', 'keydown', 'focus'] as const;
        events.forEach((name) => window.addEventListener(name, used, { passive: true }));
        window.addEventListener('pagehide', leave);
        const timer = window.setInterval(check, 5000);
        return () => {
            events.forEach((name) => window.removeEventListener(name, used));
            window.removeEventListener('pagehide', leave);
            window.clearInterval(timer);
        };
    }, [open]);
}

/** Shows the app's password in a window that stays open until its reader closes it. */
export function ShowPassword({
    siteId,
    tunnel,
    waits,
}: {
    siteId: string;
    tunnel?: string | null;
    /** You have a key, and the server does not have the latest list yet. */
    waits?: boolean;
}) {
    const [login, setLogin] = useState<AppLogin | null>(null);
    const [busy, setBusy] = useState(false);
    const mounted = useRef(true);
    useEffect(() => {
        mounted.current = true;
        return () => {
            mounted.current = false;
        };
    }, []);
    const hide = () => setLogin(null);
    useHideWhenIdle(login !== null, hide);

    async function show() {
        setBusy(true);
        try {
            const read = await ask(siteId, 'show');
            if (mounted.current) setLogin(read);
        } catch (error) {
            explain(error);
        } finally {
            if (mounted.current) setBusy(false);
        }
    }

    return (
        <>
            <Button variant="default" icon={Eye} loading={busy} onClick={() => void show()}>
                Show password
            </Button>
            <Dialog
                open={login !== null}
                onClose={hide}
                title="Your app’s database login"
                description="For a database app on your computer. Your app has it already."
                closeButton
                size="lg"
            >
                {login && <LoginDetails siteId={siteId} login={login} tunnel={tunnel} waits={waits} onDone={hide} />}
            </Dialog>
        </>
    );
}

function LoginDetails({
    siteId,
    login,
    tunnel,
    waits,
    onDone,
}: {
    siteId: string;
    login: AppLogin;
    tunnel?: string | null;
    waits?: boolean;
    onDone: () => void;
}) {
    return (
        <>
            {login.tunnel && (
                <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 text-[12.5px] leading-[18px] text-fg-2">
                    {tunnel ? (
                        <>
                            <p className="min-w-0 flex-[1_1_12rem]">Open the SSH tunnel first and leave it open.</p>
                            <CopyButton size="sm" label="Copy tunnel command" value={tunnel} />
                        </>
                    ) : waits ? (
                        <p>
                            This works through an SSH tunnel. The server does not have the latest change yet, so the
                            tunnel is not ready. Sokmo tries again within five minutes.
                        </p>
                    ) : (
                        <p>
                            This works through an SSH tunnel, and you have no site key yet.{' '}
                            <Link className="tap-compact text-fg underline" href={`/sites/${siteId}/settings`}>
                                Add one in Settings
                            </Link>
                        </p>
                    )}
                </div>
            )}
            <LoginRows login={login} />
            <p className="text-[12px] leading-[18px] text-fg-muted">
                The Diary says that you looked. This window closes after 5 minutes without use.
            </p>
            <div className="flex flex-wrap justify-end gap-2 max-sm:*:grow">
                <CopyButton label="Copy connection" value={login.url} />
                <Button onClick={onDone}>Done</Button>
            </div>
        </>
    );
}

/** What a database app asks for, one line each. */
export function LoginRows({ login }: { login: AppLogin }) {
    const rows: Array<[string, string]> = [
        ['Host', login.host],
        ['Port', String(login.port)],
        ['Database', login.database],
        ['User', login.user],
        ['Password', login.password],
    ];
    return (
        <dl className="divide-y divide-line-muted rounded-lg border border-line bg-sunken">
            {rows.map(([name, value]) => (
                <div key={name} className="flex min-h-11 items-center gap-3 py-1.5 pr-2 pl-3.5">
                    <dt className="w-[68px] shrink-0 text-[12.5px] text-fg-muted">{name}</dt>
                    <dd className="min-w-0 flex-1 font-mono text-[12.5px] leading-5 text-fg select-all [overflow-wrap:anywhere]">
                        {value}
                    </dd>
                    <CopyButton size="sm" variant="invisible" aria-label={`Copy ${name.toLowerCase()}`} value={value} />
                </div>
            ))}
        </dl>
    );
}

/** Puts the whole login on the clipboard without showing it. */
export function CopyConnection({ siteId }: { siteId: string }) {
    const [busy, setBusy] = useState(false);
    const [copied, setCopied] = useState(false);
    useEffect(() => {
        if (!copied) return;
        const timer = window.setTimeout(() => setCopied(false), 2000);
        return () => window.clearTimeout(timer);
    }, [copied]);

    async function copy() {
        // Asked first: a look that ends nowhere does not belong in the Diary.
        if (!navigator.clipboard) {
            notify('error', 'This browser blocked the clipboard. Use Show password and copy by hand.');
            return;
        }
        setBusy(true);
        const url = ask(siteId, 'copy').then((login) => login.url);
        try {
            if (typeof ClipboardItem === 'undefined' || !navigator.clipboard.write) {
                await navigator.clipboard.writeText(await url);
            } else {
                // Safari only takes what was promised at the click itself.
                const text = url.then((value) => new Blob([value], { type: 'text/plain' }));
                await navigator.clipboard.write([new ClipboardItem({ 'text/plain': text })]);
            }
            setCopied(true);
        } catch {
            // Either the server said no, or the clipboard did.
            url.then(
                () => notify('error', 'Couldn’t reach the clipboard. Use Show password and copy by hand.'),
                explain,
            );
        } finally {
            setBusy(false);
        }
    }

    return (
        <Button icon={copied ? Check : Copy} loading={busy} onClick={() => void copy()}>
            <span aria-live="polite">{copied ? 'Copied' : 'Copy connection'}</span>
        </Button>
    );
}
