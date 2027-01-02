import { tile } from '@/components/Tile';
import { cn } from '@/lib/cn';
import { router } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { FormAlert } from '@/components/FormAlert';
import { Check } from '@/components/icons';
import { SCOPES } from '@/components/ScopePicker';
import { expiredPage } from '@/lib/panelHttp';
import type { SavedScope } from '@/types/models';

interface AllowedApp {
    nonce: string;
    client_name: string;
    redirect_host: string;
    workspace: string;
    scope: SavedScope;
}

/** Long enough to read the title and the app's name. */
const LEAVE_AFTER_MS = 1500;

/** After Allow. `app` is null once the browser has moved on, or when it took too long. */
export default function Allowed({ app }: { app: AllowedApp | null }) {
    // The prop is cleared on the way out (see `leave`), while this page is still on screen.
    const [shown] = useState(app);
    return <AuthFrame features={false}>{shown ? <Shown app={shown} /> : <Over />}</AuthFrame>;
}

function Shown({ app }: { app: AllowedApp }) {
    if (app.scope !== 'unknown') return <Leaving app={app} />;
    return (
        <Still title="This access is unknown">
            This version of Sokmo does not know the access that you allowed, so <bdi>{app.client_name}</bdi> cannot
            connect until you update Sokmo and start again from the app.
        </Still>
    );
}

function Leaving({ app }: { app: AllowedApp }) {
    const [busy, setBusy] = useState(false);
    const [failed, setFailed] = useState(false);
    const sent = useRef(false);
    const access = SCOPES.find((option) => option.value === app.scope)!;

    const leave = useCallback(() => {
        if (sent.current) return;
        sent.current = true;
        setBusy(true);
        setFailed(false);
        const stay = () => {
            sent.current = false;
            setBusy(false);
            setFailed(true);
            // This page says it, so the message for a change without an answer does not.
            return false;
        };
        // The browser keeps props in its history. Without this, Back would show this page as if it still waits.
        router.replaceProp('app', null);
        router.post(
            '/oauth/allowed',
            { nonce: app.nonce },
            {
                onError: () => void stay(),
                onHttpException: ({ status, headers }) => stay() || expiredPage(status, headers),
                onNetworkError: stay,
            },
        );
    }, [app.nonce]);

    useEffect(() => {
        if (busy || failed) return;
        const timer = window.setTimeout(leave, LEAVE_AFTER_MS);
        return () => window.clearTimeout(timer);
    }, [busy, failed, leave]);

    return (
        <div className="flex flex-col gap-5 ui-enter">
            <header className="flex flex-col gap-3">
                <span aria-hidden="true" className={cn(tile.md, 'bg-success-muted text-success-fg')}>
                    <Check size={18} />
                </span>
                <h1 className="w-fit text-[21px] font-semibold leading-tight tracking-tight outline-offset-4">
                    Access allowed
                </h1>
            </header>
            <dl className="flex flex-col divide-y divide-line rounded-md border border-line bg-sunken px-3 text-[13px]">
                <Row label="App">
                    <bdi>{app.client_name}</bdi>
                </Row>
                <Row label="Workspace">{app.workspace}</Row>
                <Row label="Access">
                    {access.label}
                    <span className="block text-xs font-normal text-fg-muted">{access.description}</span>
                </Row>
            </dl>
            <p className="text-[13px] text-pretty text-fg-muted wrap-anywhere">
                Taking you back to <bdi className="font-medium text-fg">{app.client_name}</bdi> at{' '}
                <bdi className="font-mono text-[12px] text-fg-2">{app.redirect_host}</bdi>
            </p>
            <FormAlert messages={[failed ? 'Sokmo could not take you back. Try again.' : null]} />
            <ActionBar>
                <Button onClick={leave} loading={busy}>
                    Continue
                </Button>
            </ActionBar>
        </div>
    );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <div className="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-3 py-2.5">
            <dt className="text-fg-muted">{label}</dt>
            <dd className="font-medium text-fg wrap-anywhere">{children}</dd>
        </div>
    );
}

function Over() {
    return (
        <Still title="Nothing left to do here">
            This sign-in is over, so you can close this page. If your app is not connected, start again from the app.
        </Still>
    );
}

/** Nothing goes on from here by itself. */
function Still({ title, children }: { title: string; children: React.ReactNode }) {
    return (
        <div className="flex flex-col gap-5">
            <div className="flex flex-col gap-2">
                <h1 className="w-fit text-[21px] font-semibold leading-tight tracking-tight outline-offset-4">
                    {title}
                </h1>
                <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">{children}</p>
            </div>
            <ActionBar>
                <Button href="/agents" variant="default">
                    Open AI clients
                </Button>
            </ActionBar>
        </div>
    );
}
