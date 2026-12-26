import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { panelJson, responseStatus } from '@/lib/panelHttp';
import type { PanelUpdateProgress, PanelUpdates } from '@/types/pages';
import type { PanelSecurity, SharedProps } from '@/types/shared';

import { ConfirmButton, CopyButton } from './Actions';
import { Banner } from './Banner';
import { Button } from './Button';
import { Card, CardHeader } from './Card';
import { CommandBox, CommandText } from './CommandBox';
import { OutputText } from './deploy/OutputText';
import { FormAlert } from './FormAlert';
import { StepChecklist, type StepState } from './Steps';
import { Time } from './Time';

const ABOUT = '/settings/about';
const UPDATE = '/settings/about/update';
const INSTALL = 'curl -fsSL https://sokmo.io/install.sh | sudo bash';
/** More of them stand on the About page. */
const PROBLEMS_IN_NOTICE = 3;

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
    const { release, updater_installed, check_daily } = updates;
    const security = updates.security?.gone ? null : updates.security;
    const { post, processing, errors } = useForm({ version: release.version });
    const header = (
        <CardHeader
            id="panel-release-title"
            title={security ? urgentTitle(security) : `Sokmo ${release.version} is ready`}
            icon={security ? 'security' : 'badge-up'}
            description={
                release.published_at && (
                    <>
                        Released <Time at={release.published_at} />
                    </>
                )
            }
        />
    );
    const messages = (
        <FormAlert
            messages={[failed && 'The last try failed. You can see what happened below.', ...Object.values(errors)].map(
                (message) => message || null,
            )}
        />
    );
    const command = (security || !updater_installed) && (
        <div className="flex flex-col gap-2">
            <p className="text-[12.5px] leading-relaxed text-fg-2">
                {updater_installed
                    ? 'Press Update now, or run this on the panel’s server as a user with sudo:'
                    : 'This server can’t update from here yet. Run this on it once, as a user with sudo. After that you update from this page.'}
            </p>
            <CommandBox value={INSTALL} label="Copy command" />
        </div>
    );
    const start = updater_installed && (
        <ConfirmButton
            variant="primary"
            confirmVariant="primary"
            icon="deploy"
            question={`Update Sokmo to ${release.version}?`}
            description={`Running deploys and setups finish first, and new ones wait. The panel is away for a moment while it restarts. Your apps keep running. The database is backed up first, and if the new version doesn’t start, v${panel_version} comes back.`}
            confirmLabel="Update now"
            busyLabel="Starting"
            busy={processing}
            onConfirm={() => post(UPDATE, { preserveScroll: true })}
        >
            Update now
        </ConfirmButton>
    );
    const link = (
        <a
            href={release.url}
            target="_blank"
            rel="noreferrer"
            className="inline-flex items-center self-start rounded-md py-1.5 text-[12.5px] font-medium text-accent-fg hover:underline"
        >
            See it on GitHub
        </a>
    );
    if (security) {
        return (
            <Card as="section" aria-labelledby="panel-release-title">
                {/* Only what is wrong and what to do is red. It lies on the outline of the card. */}
                <div className="-m-px rounded-t-lg border border-danger-line bg-danger-muted">
                    {header}
                    <div className="flex flex-col gap-3.5 px-4 pt-1 pb-4">
                        <Problems problems={security.problems} />
                        {messages}
                        <NotChecked version={release.version} security={security} />
                        {command}
                        {start && <div>{start}</div>}
                    </div>
                </div>
                <div className="flex flex-col gap-2 px-4 pt-4 pb-3">
                    {release.notes && <Notes notes={release.notes} />}
                    {link}
                </div>
            </Card>
        );
    }
    return (
        <Card as="section" tone="accent" aria-labelledby="panel-release-title">
            {header}
            <div className="flex flex-col gap-3.5 px-4 pt-1 pb-4">
                {release.notes && <Notes notes={release.notes} />}
                {messages}
                {!release.signed && (
                    <p className="text-[12.5px] leading-relaxed text-fg-muted">
                        Sokmo couldn’t check the signature of this release yet, so it can’t say whether it closes a
                        security problem. {check_daily ? 'It tries again by itself.' : 'Press Check now to try again.'}
                    </p>
                )}
                {command}
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                    {start}
                    {link}
                </div>
            </div>
        </Card>
    );
}

/** The panel has a problem, and the release that closes it was taken back. */
export function ReleaseGoneCard({ security, looks }: { security: PanelSecurity; looks: boolean }) {
    return (
        <Card as="section" tone="danger" aria-labelledby="panel-security-title">
            <CardHeader id="panel-security-title" title={goneTitle(security)} icon="security" />
            <div className="flex flex-col gap-2 px-4 pt-1 pb-4">
                <Problems problems={security.problems} />
                <Gone security={security} looks={looks} />
            </div>
        </Card>
    );
}

const problemCount = ({ problems }: PanelSecurity) =>
    problems.length === 1 ? 'a security problem' : `${problems.length} security problems`;
const urgentTitle = (security: PanelSecurity) =>
    `Update Sokmo now: ${security.closed_by} closes ${problemCount(security)}`;
const goneTitle = (security: PanelSecurity) => `This panel has ${problemCount(security)}`;

function Gone({ security, looks }: { security: PanelSecurity; looks: boolean }) {
    return (
        <p className="text-[12.5px] leading-relaxed text-fg-muted">
            GitHub does not show {security.closed_by} any more. That version closes{' '}
            {security.problems.length === 1 ? 'it' : 'them'}.{' '}
            {looks ? 'Sokmo looks again by itself.' : 'Press Check now to look again.'}
        </p>
    );
}

/** A newer version than the one that was checked is on offer. */
function NotChecked({ version, security }: { version: string | null; security: PanelSecurity }) {
    if (version === security.closed_by) return null;
    return (
        <p className="text-[12.5px] leading-relaxed text-fg-muted">
            {version} is out too, but its signature is not checked yet.
        </p>
    );
}

function Problems({ problems, className }: { problems: string[]; className?: string }) {
    const list = problems.length > 1;
    return (
        <ul className={cn('flex flex-col gap-1 text-[12.5px] leading-relaxed text-fg-2', className)}>
            {problems.map((problem) => (
                <li key={problem} className={list ? 'ml-4 list-item list-disc' : undefined}>
                    {problem}
                </li>
            ))}
        </ul>
    );
}

type Notice = NonNullable<SharedProps['panel_release']>;

/** Stays until the update is there. "Remind me tomorrow" hides it for one person and one day. */
function SecurityNotice({ version, security }: { version: string | null; security: NonNullable<Notice['security']> }) {
    const later = useForm({ version: security.closed_by });
    const check = useForm({});
    const { gone, problems } = security;
    const more = problems.length - PROBLEMS_IN_NOTICE;
    return (
        <Banner
            tone="bad"
            icon="security"
            role="alert"
            folded
            wide
            title={`${gone ? goneTitle(security) : urgentTitle(security)}.`}
            detail={
                <>
                    <Problems problems={problems.slice(0, PROBLEMS_IN_NOTICE)} className="mt-0.5" />
                    {more > 0 && <p className="mt-1 text-[12.5px] text-fg-2">And {more} more.</p>}
                    {gone ? (
                        <Gone security={security} looks={security.looks} />
                    ) : (
                        <>
                            <NotChecked version={version} security={security} />
                            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[12.5px] text-fg-muted">
                                Or on the panel’s server:
                                <code className="font-mono text-[11.5px] text-code-fg select-all [overflow-wrap:anywhere]">
                                    <CommandText value={INSTALL} />
                                </code>
                                <CopyButton value={INSTALL} size="sm" variant="invisible" />
                            </div>
                        </>
                    )}
                </>
            }
            actions={
                <>
                    <Button
                        size="sm"
                        variant="invisible"
                        loading={later.processing}
                        onClick={() => later.post(`${ABOUT}/dismissals`, { preserveScroll: true })}
                    >
                        Remind me tomorrow
                    </Button>
                    {gone ? (
                        <Button
                            size="sm"
                            variant="default"
                            loading={check.processing}
                            loadingText="Checking"
                            onClick={() => check.post(`${ABOUT}/checks`)}
                        >
                            Check now
                        </Button>
                    ) : (
                        <Button size="sm" variant="primary" href={ABOUT}>
                            Update Sokmo
                        </Button>
                    )}
                </>
            }
        />
    );
}

/** For the panel's owner, once per release: gone after a dismissal, still on the About page. */
export function PanelReleaseNotice() {
    const { panel_release, panel_updating } = usePage().props;
    // An Overview that stays open on a screen has to hear of a security release too.
    useLivePoll(true, 300_000, ['panel_release']);
    if (!panel_release || panel_updating) return null;
    const { version, security } = panel_release;
    if (security) return security.later ? null : <SecurityNotice version={version} security={security} />;
    return (
        <Banner
            tone="info"
            icon="badge-up"
            title={`Sokmo ${version} is ready.`}
            actions={
                <>
                    <Button
                        size="sm"
                        variant="invisible"
                        onClick={() => router.post(`${ABOUT}/dismissals`, { version }, { preserveScroll: true })}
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
