import { useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Icon, type IconSource } from '@/components/Icon';
import { Plus, User, Worker } from '@/components/icons';
import { sshCommand } from '@/components/Ident';
import { FixDialog } from '@/components/server/FixDialog';
import { Skeleton } from '@/components/Skeleton';
import { StepIcon, type StepState } from '@/components/Steps';
import { tile } from '@/components/Tile';
import { cn } from '@/lib/cn';
import {
    cannot,
    changedPlaces,
    chosenBefore,
    ELSEWHERE,
    isHalfAdded,
    keptBy,
    linesFor,
    listPlaces,
    PLACES,
    placesOnAdd,
    queueNews,
    setupStates,
    sidesOf,
    unwatchedWords,
    yourLines,
    type RedisSite,
} from '@/lib/redis';
import { siteTabHref } from '@/lib/siteParts';
import type { RedisChange, RedisNow, SiteRedis } from '@/types/redis';

import { Lines } from './Lines';
import { Ways } from './Picture';
import { useRedisDialog } from './useRedisDialog';
import { useRedisSave } from './useRedisSave';

interface Props {
    page: SiteRedis;
    change?: RedisChange | null;
    now?: RedisNow | null;
    site: RedisSite;
    canManage: boolean;
    /** Why nobody can add one just now, such as a deploy that runs. */
    waits?: string;
}

/** The room that is held for a setup that was cut off, or what fits this server. */
const limitToAsk = (page: SiteRedis) => page.redis?.limit_mb ?? page.suggested;

/** Where the three are in the end: as somebody asked for it while that work runs, or as the button would do it. */
const placesAfter = (page: SiteRedis, change: Props['change'], now: Props['now']) =>
    change && setupStates(change) ? change.places : placesOnAdd(page, change, now);

/** A site without a Redis: what would change, and what Sokmo does for it. */
export function Setup(props: Props) {
    return (
        <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-2">
            <Changes {...props} />
            <Steps {...props} />
        </div>
    );
}

function Changes({ page, change, now, site }: Props) {
    const own = page.unfit === 'own_redis';
    const to = placesAfter(page, change, now);
    return (
        <Card as="section" aria-labelledby="redis-changes" className="flex flex-col">
            <CardHeader
                id="redis-changes"
                title={own ? `Where ${site.name} keeps data` : 'What changes'}
                icon="git-branch"
            />
            <div className="flex flex-1 flex-col gap-4 border-t border-line-muted p-4 pt-3">
                <Ways title="Now" site={site} kept={keptBy(page, site)} />
                {!own && <Ways title="After setup" site={site} kept={keptBy(page, site, to)} fresh="Redis" />}
                {!own && (
                    <ul className="mt-auto grid gap-2 text-[12.5px] leading-[18px] text-fg-2">
                        {!to.queue && (
                            <Note icon={Worker}>
                                <QueueNote {...{ page, change, now, site }} />
                            </Note>
                        )}
                        {!to.sessions && <Note icon={User}>People stay signed in, even if Redis fills up.</Note>}
                    </ul>
                )}
            </div>
        </Card>
    );
}

function QueueNote({ page, change, now, site }: Pick<Props, 'page' | 'change' | 'now' | 'site'>) {
    const at = sidesOf(page, 'queue', site).now;
    if (page.queue_elsewhere) return ELSEWHERE;
    if (page.queue_blocked) return page.queue_blocked;
    if (now === undefined && !page.agent) return <Skeleton className="w-52" />;
    if (now?.waiting.state === 'some') return queueNews(now.waiting, at).words;
    if (page.unwatched !== null && chosenBefore(page, change)?.queue) return unwatchedWords(page.unwatched, site);
    return 'You can move the queue to Redis later, once it is empty.';
}

function Note({ icon, children }: { icon: IconSource; children: ReactNode }) {
    return (
        <li className="grid grid-cols-[16px_minmax(0,1fr)] gap-x-2.5">
            <span className="grid h-[18px] place-items-center text-fg-muted">
                <Icon name={icon} size={16} />
            </span>
            <span className="text-pretty">{children}</span>
        </li>
    );
}

function Steps({ page, change, now, site, canManage, waits }: Props) {
    const states = setupStates(change);
    const limit = change && states ? change.limit_mb : limitToAsk(page);
    const to = placesAfter(page, change, now);
    const moves = listPlaces(PLACES.filter((place) => to[place])).toLowerCase();
    return (
        <Card as="section" aria-labelledby="redis-setup" className="flex flex-col">
            <CardHeader
                id="redis-setup"
                title={
                    page.unfit === 'own_redis'
                        ? 'A Redis from Sokmo instead'
                        : `Setup on ${site.server_name ?? 'the server'}`
                }
                icon="server"
            />
            <ol className="flex-1 border-t border-line-muted p-4">
                <Step icon="memory" state={states?.[0]} title="Sokmo installs Redis">
                    {limit ? `It sets a ${limit} MB limit for this server.` : 'It sets a limit that fits this server.'}
                </Step>
                <Step icon="settings" state={states?.[1]} title="Sokmo fills in the app settings">
                    You don’t need to type anything.
                </Step>
                <Step icon="refresh" state={states?.[2]} title="Sokmo restarts the app processes" last>
                    {page.ran
                        ? `${moves ? `Redis takes over the ${moves} right away.` : 'Your app can use Redis then.'} It starts empty.`
                        : 'Your app does not run yet, so its first deploy does this.'}
                </Step>
            </ol>
            <Foot {...{ page, change, now, site, canManage, waits }} working={states !== null} />
        </Card>
    );
}

function Step({
    icon,
    title,
    state,
    last = false,
    children,
}: {
    icon: IconSource;
    title: string;
    /** Only while the setup runs. */
    state?: StepState;
    last?: boolean;
    children: ReactNode;
}) {
    return (
        <li className={cn('relative flex gap-3', !last && 'pb-5')} aria-current={state === 'running' || undefined}>
            {!last && <i aria-hidden="true" className="absolute top-9 bottom-0 left-[17.5px] border-l border-line" />}
            <span
                aria-hidden="true"
                className={cn(tile.md, 'border border-line bg-raised text-fg-2', state === 'pending' && 'opacity-60')}
            >
                {state && state !== 'pending' ? <StepIcon state={state} size={16} /> : <Icon name={icon} size={18} />}
            </span>
            <div className="min-w-0">
                <h3 className="text-[13px] leading-[18px] font-medium text-fg">{title}</h3>
                <p className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">{children}</p>
            </div>
        </li>
    );
}

function Foot({
    page,
    change,
    now,
    site,
    canManage,
    waits,
    working,
}: Props & {
    working: boolean;
}) {
    const [updates, setUpdates] = useState(false);
    const why = cannot(page);
    const at = sidesOf(page, 'queue', site).now;
    // The queue would leave another Redis, and nobody can count what waits there.
    const stuck = page.places.queue && now?.waiting.state === 'unknown';
    if (working)
        return (
            <FootLine>It usually takes less than a minute, and the first Redis on a server a little longer.</FootLine>
        );
    if (!canManage) return <FootLine>Owners and admins of the team can add Redis.</FootLine>;
    switch (why) {
        case 'agent':
            return page.agent?.has ? (
                <FootLine
                    action={
                        <Button aria-haspopup="dialog" onClick={() => setUpdates(true)}>
                            Update the agent
                        </Button>
                    }
                >
                    One command, if you do not want to wait.
                    <FixDialog
                        kind={updates ? 'agent' : null}
                        onClose={() => setUpdates(false)}
                        server={site.server_name ?? 'the server'}
                        ssh={sshCommand(site.server_ip ?? '')}
                        sites={[]}
                    />
                </FootLine>
            ) : (
                <FootLine action={<Button href={`/servers/${page.agent?.server}/access`}>Open the server</Button>}>
                    The page of the server has the button for it.
                </FootLine>
            );
        case 'own_redis':
            return (
                <FootLine
                    action={
                        <Button variant="default" href={siteTabHref(site.id, 'environment')}>
                            Open Environment
                        </Button>
                    }
                >
                    To get one from Sokmo, take REDIS_HOST, REDIS_PORT and REDIS_URL out first.
                </FootLine>
            );
        case 'one_database':
            return (
                <FootLine action={<Button href={siteTabHref(site.id, 'environment')}>Open Environment</Button>}>
                    Or take both out, and Laravel uses 0 and 1.
                </FootLine>
            );
        case 'one_connection':
            return (
                <FootLine action={<Button href={siteTabHref(site.id, 'environment')}>Open Environment</Button>}>
                    Take REDIS_CACHE_CONNECTION, REDIS_QUEUE_CONNECTION and SESSION_CONNECTION out, and Laravel keeps
                    them apart.
                </FootLine>
            );
        case 'not_built_with_redis':
            return <FootLine>Sokmo looks at the code again after each deploy.</FootLine>;
        case 'room':
            return <FootLine>Lower the limit of another Redis there, or give the server more memory.</FootLine>;
    }
    if (stuck)
        return (
            <FootLine action={<Button href={siteTabHref(site.id, 'environment')}>Open Environment</Button>}>
                {queueNews(now?.waiting, at).words} When it is empty, set QUEUE_CONNECTION to another place first.
            </FootLine>
        );
    return <AddFoot {...{ page, change, now, site, waits }} />;
}

function FootLine({ children, action }: { children: ReactNode; action?: ReactNode }) {
    return (
        <div className="flex min-h-14 flex-wrap items-center justify-end gap-x-4 gap-y-3 border-t border-line-muted px-4 py-3">
            <div className="min-w-0 flex-[1_1_12rem] text-[12.5px] leading-[18px] text-pretty text-fg-muted">
                {children}
            </div>
            {action}
        </div>
    );
}

function AddFoot({ page, change, now, site, waits }: Omit<Props, 'canManage'>) {
    const dialog = useRedisDialog(page);
    const asks = dialog.open;
    const { busy, error, save, forget } = useRedisSave(site.id);
    const half = isHalfAdded(page, now);
    const places = placesOnAdd(page, change, now);
    const yours = yourLines(linesFor(page, places));
    const add = () =>
        save(
            {
                kind: 'add',
                redis: page.redis?.id,
                limit_mb: limitToAsk(page) ?? page.least,
                places: changedPlaces(page, places),
                replaces: yours.map(({ key }) => key),
            },
            dialog.close,
        );
    return (
        <>
            {error && !asks && <FormAlert messages={[error]} className="mx-4 mb-3" />}
            <FootLine
                action={
                    <Button
                        icon={half ? undefined : Plus}
                        disabled={Boolean(waits)}
                        loading={busy && !asks}
                        loadingText={half ? 'Finishing' : 'Adding'}
                        aria-haspopup={yours.length ? 'dialog' : undefined}
                        onClick={() => {
                            forget();
                            if (yours.length) dialog.ask();
                            else add();
                        }}
                    >
                        {half ? 'Finish setup' : 'Add Redis'}
                    </Button>
                }
            >
                {waits ?? 'It usually takes less than a minute.'}
            </FootLine>
            <Dialog
                open={asks}
                onClose={dialog.close}
                locked={busy}
                size="lg"
                title={yours.length === 1 ? 'Replace a setting of yours?' : 'Replace settings of yours?'}
                description="Somebody of your team chose these. When you remove Redis later, they do not come back by themselves."
            >
                <Lines lines={yours} />
                <FormAlert messages={[error]} />
                <ActionBar cancel={dialog.close} busy={busy}>
                    <Button loading={busy} loadingText="Adding" onClick={add}>
                        Replace and add Redis
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}
