import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import { plural } from '@/lib/format';
import { panelJson, responseStatus } from '@/lib/panelHttp';
import type { PanelUpdateProgress, PanelUpdates } from '@/types/pages';

import { ConfirmButton } from './Actions';
import { Banner } from './Banner';
import { Button } from './Button';
import { Card, CardHeader } from './Card';
import { CommandBox } from './CommandBox';
import { OutputText } from './deploy/OutputText';
import { FormAlert } from './FormAlert';
import { StepChecklist, type StepState } from './Steps';
import { Time } from './Time';

const ABOUT = '/settings/about';
const UPDATE = '/settings/about/update';

/** The updater's steps, in order. */
const steps = [
    ['download', 'Download the release'],
    ['verify', 'Check its signature'],
    ['prepare', 'Prepare the new version'],
    ['backup', 'Back up the database'],
    ['migrate', 'Update the database'],
    ['restart', 'Restart the panel'],
    ['health', 'Check that it answers'],
] as const;

export function isActive(update: PanelUpdateProgress | null): boolean {
    return update?.status === 'waiting' || update?.status === 'running';
}

export function stepItems({ status, step }: Pick<PanelUpdateProgress, 'status' | 'step'>) {
    const at = steps.findIndex(([key]) => key === step);
    return steps.map(([key, label], index) => {
        let state: StepState = 'pending';
        if (status === 'succeeded' || index < at) state = 'ok';
        else if (index === at) state = status === 'failed' ? 'failed' : 'running';
        return { key, label, state };
    });
}

/** Release notes are Markdown. Its headings and lists stay, its other marks go. */
export function noteLines(notes: string): { kind: 'heading' | 'item' | 'text'; text: string }[] {
    return notes
        .split(/\r?\n/)
        .filter((line) => line.trim())
        .map((line) => {
            const [, mark = '', rest] = /^\s*(#{1,6}\s+|[-*]\s+)?(.*)$/.exec(line)!;
            const text = rest.replace(/\[([^\]]+)\]\([^)\s]+\)/g, '$1').replace(/\*\*|`/g, '');
            return { kind: mark.startsWith('#') ? 'heading' : mark ? 'item' : 'text', text };
        });
}

function Notes({ notes }: { notes: string }) {
    return (
        <div
            role="region"
            aria-label="What is new"
            tabIndex={0}
            className="flex max-h-80 flex-col gap-1.5 overflow-y-auto text-[12.5px] leading-relaxed text-fg-2 [overflow-wrap:anywhere]"
        >
            {noteLines(notes).map(({ kind, text }, index) =>
                kind === 'heading' ? (
                    <h3 key={index} className="font-semibold text-fg not-first:mt-2">
                        {text}
                    </h3>
                ) : (
                    <p key={index} className={kind === 'item' ? 'list-item list-disc ml-4' : undefined}>
                        {text}
                    </p>
                ),
            )}
        </div>
    );
}

/**
 * Follows an update from the page that started it. The panel restarts halfway, so a request that
 * fails is expected, and the page has to load again to get the new release's files.
 */
export function usePanelUpdate(last: PanelUpdateProgress | null) {
    const [update, setUpdate] = useState(last);
    const [seen, setSeen] = useState(last);
    const [away, setAway] = useState(false);
    if (last !== seen) {
        setSeen(last);
        setUpdate(last);
    }
    const active = isActive(update);

    useEffect(() => {
        if (!active) return;
        let timer: number | undefined;
        const request = new AbortController();
        async function read() {
            try {
                const next = await panelJson<PanelUpdateProgress | null>({
                    method: 'get',
                    url: UPDATE,
                    signal: request.signal,
                });
                if (request.signal.aborted) return;
                setAway(false);
                setUpdate(next);
                if (next?.status === 'succeeded') return window.location.reload();
                if (!isActive(next)) return router.reload();
            } catch (error) {
                if (request.signal.aborted) return;
                const status = responseStatus(error);
                if (status === 401 || status === 403) return window.location.reload();
                setAway(true);
            }
            timer = window.setTimeout(read, 1500);
        }
        timer = window.setTimeout(read, 1500);
        return () => {
            request.abort();
            window.clearTimeout(timer);
        };
    }, [active]);

    return { update, active, away };
}

export function PanelUpdateCard({ update, away }: { update: PanelUpdateProgress; away: boolean }) {
    const cancel = useForm({});
    const waiting = update.status === 'waiting';
    const failed = update.status === 'failed';
    return (
        <Card as="section" aria-labelledby="panel-update-title">
            <CardHeader
                id="panel-update-title"
                title={failed ? `The update to ${update.to_version} failed` : `Updating to ${update.to_version}`}
                icon={failed ? 'alert' : 'deploy'}
                description={failed && update.finished_at ? <Time at={update.finished_at} /> : undefined}
                actions={
                    waiting && (
                        <Button
                            size="sm"
                            variant="default"
                            onClick={() => cancel.delete(UPDATE, { preserveScroll: true })}
                            loading={cancel.processing}
                        >
                            Cancel
                        </Button>
                    )
                }
            />
            <p role="status" className="px-4 pb-2 text-[12.5px] leading-relaxed text-fg-muted">
                {failed
                    ? update.error
                    : waiting
                      ? update.waiting_for > 0
                          ? `Waiting for ${plural(update.waiting_for, 'deploy or setup', 'deploys and setups')} to finish. New ones start after the update.`
                          : 'Starting. New deploys and setups wait until the update is done.'
                      : away
                        ? 'The panel is restarting. This page comes back by itself.'
                        : 'You can leave this page. Your apps keep running.'}
            </p>
            {(!failed || update.step) && <StepChecklist items={stepItems(update)} className="pb-2" />}
            {update.log && <UpdateLog text={update.log} open={failed} />}
        </Card>
    );
}

function UpdateLog({ text, open }: { text: string; open: boolean }) {
    const box = useRef<HTMLPreElement>(null);
    const atEnd = useRef(true);
    useLayoutEffect(() => {
        if (box.current && atEnd.current) box.current.scrollTop = box.current.scrollHeight;
    }, [text]);
    return (
        <details
            open={open}
            className="border-t border-line px-4 py-2.5"
            onToggle={() => {
                if (box.current) box.current.scrollTop = box.current.scrollHeight;
            }}
        >
            <summary className="min-h-7 cursor-pointer text-[12.5px] font-medium text-fg-2 hover:text-fg pointer-coarse:min-h-10 pointer-coarse:content-center">
                Log
            </summary>
            <pre
                ref={box}
                tabIndex={0}
                aria-label="Update log"
                onScroll={({ currentTarget: { scrollHeight, scrollTop, clientHeight } }) => {
                    atEnd.current = scrollHeight - scrollTop - clientHeight < 24;
                }}
                className="mt-1.5 max-h-72 overflow-auto rounded-md bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
            >
                <OutputText text={text} />
            </pre>
        </details>
    );
}

export function NewReleaseCard({
    updates,
    failed,
}: {
    updates: PanelUpdates & { release: object };
    /** The last try to install this release failed; its card is below. */
    failed: boolean;
}) {
    const { panel_version } = usePage().props;
    const { release, updater_installed } = updates;
    const { post, processing, errors } = useForm({ version: release.version });
    const host = typeof window === 'undefined' ? 'panel.example.com' : window.location.hostname;
    return (
        <Card as="section" tone="accent" aria-labelledby="panel-release-title">
            <CardHeader
                id="panel-release-title"
                title={`Sokmo ${release.version} is ready`}
                icon="badge-up"
                description={
                    release.published_at && (
                        <>
                            Released <Time at={release.published_at} />
                        </>
                    )
                }
            />
            <div className="flex flex-col gap-3.5 px-4 pt-1 pb-4">
                {release.notes && <Notes notes={release.notes} />}
                <FormAlert
                    messages={[
                        failed && 'The last try failed. You can see what happened below.',
                        ...Object.values(errors),
                    ].map((message) => message || null)}
                />
                {!updater_installed && (
                    <div className="flex flex-col gap-2">
                        <p className="text-[12.5px] leading-relaxed text-fg-muted">
                            This server can’t update from here yet. Run this on it once, as a user with sudo. After that
                            you update from this page. If you gave an email for certificates, add{' '}
                            <code className="font-mono text-[11.5px]">--email</code> again.
                        </p>
                        <CommandBox
                            value={`curl -fsSL "${release.installer_url}" | sudo bash -s -- --version ${release.version} --domain ${host}`}
                            label="Copy command"
                        />
                    </div>
                )}
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                    {updater_installed && (
                        <ConfirmButton
                            variant="primary"
                            confirmVariant="primary"
                            icon="deploy"
                            question={`Update Sokmo to ${release.version}?`}
                            description={`Running deploys and setups finish first, and new ones wait. The panel is away for a moment while it restarts. Your apps keep running. The database is backed up first, and if the new version doesn’t start, v${panel_version} comes back.`}
                            confirmLabel="Update now"
                            busyLabel="Starting…"
                            busy={processing}
                            onConfirm={() => post(UPDATE, { preserveScroll: true })}
                        >
                            Update now
                        </ConfirmButton>
                    )}
                    <a
                        href={release.url}
                        target="_blank"
                        rel="noreferrer"
                        className="inline-flex items-center rounded-md py-1.5 text-[12.5px] font-medium text-accent-fg hover:underline"
                    >
                        See it on GitHub
                    </a>
                </div>
            </div>
        </Card>
    );
}

/** For the panel's owner, once per release: gone after a dismissal, still on the About page. */
export function PanelReleaseNotice() {
    const { panel_release, panel_updating } = usePage().props;
    if (!panel_release || panel_updating) return null;
    return (
        <Banner
            tone="info"
            icon="badge-up"
            title={`Sokmo ${panel_release} is ready.`}
            actions={
                <>
                    <Button
                        size="sm"
                        variant="invisible"
                        onClick={() =>
                            router.post(`${ABOUT}/dismissals`, { version: panel_release }, { preserveScroll: true })
                        }
                    >
                        Dismiss
                    </Button>
                    <Button size="sm" variant="default" href={ABOUT}>
                        See what’s new
                    </Button>
                </>
            }
        >
            <span className="text-fg-2">Update the panel from here. Your apps keep running.</span>
        </Banner>
    );
}
