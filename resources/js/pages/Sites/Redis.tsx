import { router } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Lines } from '@/components/redis/Lines';
import { Memory } from '@/components/redis/Memory';
import { Places } from '@/components/redis/Places';
import { Questions } from '@/components/redis/Questions';
import { Bottom } from '@/components/redis/Removal';
import { Setup } from '@/components/redis/Setup';
import { useRedisDialog } from '@/components/redis/useRedisDialog';
import { useRedisSave } from '@/components/redis/useRedisSave';
import { ActionBar } from '@/components/ActionBar';
import { Dialog } from '@/components/Dialog';
import { Spinner } from '@/components/Spinner';
import { StatusMark } from '@/components/StatusLed';
import { notify } from '@/components/Toast';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import {
    answerOf,
    changedPlaces,
    isHalfAdded,
    isHigh,
    isOpen,
    linesFor,
    newsOf,
    placesOnAdd,
    yourLines,
    type RedisSite,
} from '@/lib/redis';
import type { SshAccess } from '@/types/pages';
import type { RedisChange, RedisNow, SiteRedis } from '@/types/redis';

interface Props {
    page: SiteRedis;
    change?: RedisChange | null;
    /** Undefined until the server answered. */
    now?: RedisNow | null;
    site: RedisSite;
    access?: SshAccess;
    canManage: boolean;
    /** Why nobody can change it just now, such as a deploy that runs. */
    waits?: string;
}

/** What this page can show and offer now. */
function standingOf(page: SiteRedis, change?: RedisChange | null, now?: RedisNow | null) {
    const working = isOpen(change);
    // One that never ran is a setup that waits for its end.
    const exists = page.redis !== null && !isHalfAdded(page, now);
    return {
        working,
        exists,
        /** The steps stay on the page until the site uses it. */
        has: exists && !(working && change?.kind === 'add'),
        /** Nobody knows yet what the server has. */
        unsure: exists && page.redis!.unsure,
        unread: exists && now !== undefined && !now?.status?.running,
        /** The settings of the site do not lead to it. */
        lost: exists && !page.connected && !working,
    };
}

/** The Redis of a site: without one what it would do, and with one how full it is and what the site keeps there. */
export function RedisPanel({ page, change, now: read, site, access, canManage, waits }: Props) {
    const { now, asking, ask } = useServer(read, change);
    const clock = useNow(60_000);
    const inside = useRef<HTMLDetailsElement>(null);
    useNews(change, site.name);
    const { working, exists, has, unsure, unread, lost } = standingOf(page, change, now);
    const locked = working || unsure || Boolean(waits);

    function openInside() {
        const row = inside.current;
        if (!row) return;
        row.open = true;
        row.scrollIntoView({ block: 'center' });
        row.querySelector('summary')?.focus({ preventScroll: true });
    }

    return (
        <div className="flex min-w-0 flex-col gap-3.5 text-ui">
            <Head answer={answerOf({ page, change, now, site, clock })}>
                {unread && !working && (
                    <Button variant="default" size="sm" icon="refresh" loading={asking} onClick={ask}>
                        Look again
                    </Button>
                )}
                {lost && canManage && !unread && !unsure && (
                    <Connect page={page} change={change} now={now} site={site} disabled={Boolean(waits)} />
                )}
            </Head>
            <News change={has && !lost && !unsure ? newsOf(change, clock) : null} />
            {has ? (
                <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-2">
                    <Memory {...{ page, now, site, canManage, locked }} />
                    <Places {...{ page, now, site, canManage, locked }} down={unread} quiet={isHigh(now) || lost} />
                </div>
            ) : (
                <Setup {...{ page, change, now, site, canManage, waits }} />
            )}
            <Questions
                page={exists ? page : { ...page, redis: null }}
                places={placesOnAdd(page, change, now)}
                site={site}
                access={access}
                connect={inside}
            />
            <Bottom {...{ page, now, site, canManage, locked }} onInside={exists ? openInside : undefined} />
        </div>
    );
}

function Head({ answer, children }: { answer: ReturnType<typeof answerOf>; children?: ReactNode }) {
    const { tone, title, text } = answer;
    return (
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
            <p
                role="status"
                className="flex min-w-0 flex-[1_1_18rem] items-start gap-2.5 text-[14px] leading-5 text-fg-2"
            >
                <span className="grid h-5 w-4 shrink-0 place-items-center">
                    {tone === 'busy' ? <Spinner size={16} /> : <StatusMark tone={tone} size={14} />}
                </span>
                <span className="min-w-0 text-pretty [overflow-wrap:anywhere]">
                    <b
                        className={cn(
                            'font-semibold text-fg',
                            tone === 'warn' && 'text-attention-fg',
                            tone === 'bad' && 'text-danger-fg',
                        )}
                    >
                        {title}
                    </b>{' '}
                    {text}
                </span>
            </p>
            {children}
        </div>
    );
}

const unfinished: Record<RedisChange['kind'], string> = {
    add: 'Redis is there, but the site does not use it',
    limit: 'The limit did not change',
    move: 'Nothing moved',
    remove: 'Redis was not removed',
};

const notes: Record<NonNullable<RedisChange['note_about']>, string> = {
    jobs_left: 'Some jobs are still in the old place',
    not_counted: 'Sokmo could not count the old queue again',
    queue_stays: 'The queue did not move to Redis',
    kept_yours: 'Your own settings stayed as they were',
};

/** How the last change ended, when a person has to know more than that it worked. */
function News({ change }: { change: RedisChange | null }) {
    if (!change) return null;
    return change.state === 'failed' ? (
        <Banner tone="danger" title={unfinished[change.kind]} role="status">
            {change.error}
        </Banner>
    ) : (
        <Banner
            tone={change.note_about === 'jobs_left' || change.note_about === 'not_counted' ? 'warning' : 'info'}
            title={notes[change.note_about ?? 'jobs_left']}
            role="status"
        >
            {change.note}
        </Banner>
    );
}

/** The way back to the Redis that is there, after the settings of the site led away from it. */
function Connect({
    page,
    change,
    now,
    site,
    disabled,
}: {
    page: SiteRedis;
    change?: RedisChange | null;
    now?: RedisNow | null;
    site: RedisSite;
    disabled: boolean;
}) {
    const dialog = useRedisDialog(page);
    const { busy, error, save, forget } = useRedisSave(site.id);
    const wanted = placesOnAdd(page, change, now);
    const lines = linesFor(page, wanted);
    const close = () => {
        forget();
        dialog.close();
    };
    return (
        <>
            <Button disabled={disabled} aria-haspopup="dialog" onClick={dialog.ask}>
                Connect {site.name}
            </Button>
            <Dialog
                open={dialog.open}
                onClose={close}
                locked={busy}
                size="lg"
                title={`Connect ${site.name} to its Redis?`}
                description="Sokmo writes these settings, and the app restarts for a moment. If it does not work, the old ones go back by themselves."
            >
                <Lines lines={lines} />
                <FormAlert
                    messages={[
                        page.unfit ? answerOf({ page: { ...page, redis: null }, site, clock: 0 }).text : null,
                        error,
                    ]}
                />
                <ActionBar cancel={close} busy={busy}>
                    <Button
                        loading={busy}
                        loadingText="Connecting"
                        disabled={page.unfit !== null}
                        onClick={() =>
                            save(
                                {
                                    kind: 'move',
                                    redis: dialog.redis,
                                    places: changedPlaces(page, wanted),
                                    replaces: yourLines(lines).map(({ key }) => key),
                                },
                                close,
                            )
                        }
                    >
                        Connect
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}

/** Asks the server when the page opens, and again when a change is over. */
function useServer(read: RedisNow | null | undefined, change?: RedisChange | null) {
    const [asking, setAsking] = useState(false);
    const [failed, setFailed] = useState(false);
    const ask = useCallback(() => {
        const fail = () => setFailed(true);
        router.reload({
            only: ['redis_now'],
            preserveErrors: true,
            onStart: () => setAsking(true),
            onSuccess: () => setFailed(false),
            onNetworkError: fail,
            onHttpException: fail,
            onFinish: () => setAsking(false),
        });
    }, []);
    const open = isOpen(change);
    useEffect(() => {
        if (!open) ask();
    }, [ask, open, change?.id]);
    return { now: failed ? null : read, asking, ask };
}

/** Says that a change worked, to whoever watched it. */
function useNews(change: RedisChange | null | undefined, name: string) {
    const watched = useRef(isOpen(change) ? change?.id : undefined);
    useEffect(() => {
        if (!change) return;
        if (isOpen(change)) {
            watched.current = change.id;
        } else if (watched.current === change.id) {
            watched.current = undefined;
            const words = {
                add: `${name} uses Redis now.`,
                limit: `Redis may use up to ${change.limit_mb} MB now.`,
                move: `${name} keeps its data in the new place.`,
                remove: 'Redis is gone from the server.',
            };
            if (change.state === 'done') notify('success', words[change.kind]);
        }
    }, [change?.id, change?.state]);
}
