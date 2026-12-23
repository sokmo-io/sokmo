import { usePage } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { useLivePoll } from '@/hooks/useLivePoll';
import type { ConnectedApp } from '@/types/pages';

import { Button } from './Button';
import { StatusMark } from './StatusLed';
import { Time } from './Time';
import { notify } from './Toast';

/**
 * Keeps the list of apps current while the page is on screen, and says when an app this person
 * allowed is connected, or never came back for its key.
 */
export function useAppNews(apps: ConnectedApp[], canManage: boolean): void {
    const waiting = apps.some((app) => app.state === 'waiting');
    useLivePoll(canManage && waiting, 3000, ['grants'], 'pause');
    useLivePoll(canManage && !waiting, 10_000, ['grants'], 'pause');

    const team = usePage().props.team?.id;
    const seen = useRef<{ team?: string; states: Map<string, ConnectedApp['state']> } | null>(null);
    useEffect(() => {
        const before = seen.current;
        seen.current = { team, states: new Map(apps.map((app) => [app.id, app.state])) };
        if (!before || before.team !== team) return;
        for (const app of apps) {
            if (!app.mine || before.states.get(app.id) === app.state) continue;
            if (app.state === 'connected') notify('success', `${app.name} is connected.`);
            if (app.state === 'expired') notify('warning', `${app.name} did not finish connecting.`);
        }
    }, [apps, team]);
}

function showSetup() {
    const title = document.getElementById('connect-title');
    if (!title) return;
    title.tabIndex = -1;
    title.focus({ preventScroll: true });
    title.closest('section')?.scrollIntoView({ block: 'center' });
}

/** The same in one line, for a row that opens the rest. */
export function AppState({ app }: { app: ConnectedApp }) {
    if (app.state === 'waiting') return <span className="text-info-fg">Waiting for the app</span>;
    if (app.state === 'expired') return <span className="text-attention-fg">Did not finish connecting</span>;
    return (
        <>
            <span className="text-success-fg">Connected</span> ·{' '}
            {app.last_used_at ? <Time at={app.last_used_at} prefix="last used " /> : 'never used'}
        </>
    );
}

/** Where an app is: waiting for its key, too late for it, or connected. */
export function AppProgress({
    app,
    onLeave,
}: {
    app: ConnectedApp;
    /** Closes the sheet it stands in, before the page shows the setup. */
    onLeave?: () => void;
}) {
    if (app.state === 'waiting') {
        return (
            <p className="flex items-baseline gap-1.5 text-fg-2">
                <StatusMark tone="info" className="translate-y-px" />
                <span className="min-w-0 wrap-anywhere">
                    Waiting for <bdi>{app.name}</bdi>
                </span>
            </p>
        );
    }
    if (app.state === 'expired') {
        return (
            <div className="flex flex-col items-start gap-2">
                <p className="flex items-baseline gap-1.5 text-attention-fg">
                    <StatusMark tone="warn" className="translate-y-px" />
                    <span className="prose-width min-w-0 wrap-anywhere">
                        <bdi>{app.name}</bdi> did not collect its key in time, so it has no access. Start again from the
                        app.
                    </span>
                </p>
                <Button
                    size="sm"
                    variant="default"
                    onClick={() => {
                        onLeave?.();
                        if (onLeave) window.setTimeout(showSetup);
                        else showSetup();
                    }}
                >
                    Show setup steps
                </Button>
            </div>
        );
    }
    return (
        <p className="flex flex-wrap items-baseline gap-x-1.5">
            <StatusMark tone="ok" className="translate-y-px" />
            <span>Connected</span>
            <span aria-hidden="true">·</span>
            {app.last_used_at ? <Time at={app.last_used_at} prefix="last used " /> : 'never used'}
        </p>
    );
}

/** What to ask a new app first, over the whole width of its row. */
export function AppExamples({ examples }: { examples: string[] }) {
    if (!examples.length) return null;
    return (
        <div className="basis-full ui-enter">
            <div className="flex max-w-[60ch] flex-col gap-1.5 rounded-md border border-line bg-sunken px-3 py-2.5 text-[12.5px]">
                <p className="font-medium text-fg">Ready. Try asking:</p>
                <ul className="flex flex-col gap-1 text-fg-2">
                    {examples.map((example) => (
                        <li key={example} className="wrap-anywhere">
                            “{example}”
                        </li>
                    ))}
                </ul>
            </div>
        </div>
    );
}
