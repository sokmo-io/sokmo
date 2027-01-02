import { useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Icon, type IconSource } from '@/components/Icon';
import { Bolt, User, Worker } from '@/components/icons';
import { Picker } from '@/components/Picker';
import { Skeleton } from '@/components/Skeleton';
import {
    ELSEWHERE,
    HORIZON_HOLDS,
    horizonWords,
    linesFor,
    placeLabel,
    queueNews,
    sidesOf,
    unwatchedWords,
    yourLines,
    type Keeper,
    type RedisSite,
} from '@/lib/redis';
import type { RedisNow, RedisPlace, SiteRedis } from '@/types/redis';

import { Lines } from './Lines';
import { KeeperMark } from './Picture';
import { useRedisDialog, type RedisDialog } from './useRedisDialog';
import { useRedisSave } from './useRedisSave';

interface Props {
    page: SiteRedis;
    now?: RedisNow | null;
    site: RedisSite;
    canManage: boolean;
    locked: boolean;
    /** Redis does not answer, so nothing can move there. */
    down: boolean;
    /** Another button on the page matters more now. */
    quiet: boolean;
}

/** Where the site keeps its cache, queue and sign-ins, each with its choice. */
export function Places({ page, now, site, canManage, locked, down, quiet }: Props) {
    const [asked, setAsked] = useState<RedisPlace>('cache');
    const dialog = useRedisDialog(page);
    const ask = (place: RedisPlace) => {
        setAsked(place);
        dialog.ask();
    };
    const queue = sidesOf(page, 'queue', site);
    const reason = page.queue_elsewhere ? ELSEWHERE : page.queue_blocked;
    const news = reason
        ? { moves: false, words: reason }
        : now === undefined
          ? null
          : queueNews(now?.waiting ?? { state: 'unknown', why: 'no_answer' }, queue.now);
    const choice = (place: RedisPlace, held = false) => {
        const { now: at, other } = sidesOf(page, place, site);
        if (!canManage) return <Fixed keeper={at} />;
        return (
            <Picker
                size="bar"
                label={placeLabel[place]}
                className="w-[152px]"
                value={at.name}
                disabled={locked || held || !page.connected || Boolean(page.agent) || (down && !page.places[place])}
                options={[at, other].map((keeper) => ({
                    value: keeper.name,
                    label: keeper.name,
                    icon: (
                        // The logo of MySQL is wider than the others, and the names stand under each other.
                        <span className="grid min-w-6 place-items-center">
                            <KeeperMark keeper={keeper} size={16} />
                        </span>
                    ),
                }))}
                onChange={(name) => name !== at.name && ask(place)}
            />
        );
    };
    const ready = !page.places.queue && news?.moves && canManage && page.connected && !page.agent && !down;
    return (
        <Card as="section" aria-labelledby="redis-places" className="flex flex-col">
            <CardHeader id="redis-places" title={`Where ${site.name} keeps data`} icon="redis" />
            <ul className="flex flex-1 flex-col divide-y divide-line-muted border-t border-line-muted">
                <Row icon={Bolt} place="cache" control={choice('cache')}>
                    Saved answers help pages load faster.
                </Row>
                <Row
                    icon={Worker}
                    place="queue"
                    control={
                        ready ? (
                            <Button
                                variant={quiet ? 'default' : 'primary'}
                                disabled={locked}
                                aria-haspopup="dialog"
                                onClick={() => ask('queue')}
                            >
                                Move to Redis
                            </Button>
                        ) : (
                            choice('queue', !news?.moves || site.horizon)
                        )
                    }
                >
                    {news ? news.words : <Skeleton className="w-40" />}
                    <HorizonNote page={page} site={site} />
                </Row>
                <Row icon={User} place="sessions" control={choice('sessions')}>
                    {page.places.sessions
                        ? 'If Redis fills up, it can sign people out.'
                        : 'People stay signed in if Redis fills up.'}
                </Row>
            </ul>
            <Move place={asked} {...{ dialog, page, site }} />
        </Card>
    );
}

/** Who does the jobs of an app with Horizon, once they are in Redis. */
function HorizonNote({ page, site }: { page: SiteRedis; site: RedisSite }) {
    if (!page.places.queue || !(site.horizon || page.horizon)) return null;
    return (
        <span className="block pt-1">
            {site.horizon
                ? `${HORIZON_HOLDS} To move them, choose the usual workers in Settings first.`
                : horizonWords(site)}
        </span>
    );
}

function Row({
    icon,
    place,
    control,
    children,
}: {
    icon: IconSource;
    place: RedisPlace;
    control: ReactNode;
    children: ReactNode;
}) {
    return (
        <li className="flex min-h-[72px] shrink-0 grow basis-auto flex-wrap items-center justify-end gap-3 px-4 py-3">
            <Icon name={icon} size={16} className="shrink-0 text-fg-2 max-sm:hidden" />
            <div className="min-w-0 flex-[1_1_120px]">
                <h3 className="text-[13px] leading-5 font-medium text-fg">{placeLabel[place]}</h3>
                <p className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">{children}</p>
            </div>
            <div className="shrink-0">{control}</div>
        </li>
    );
}

function Fixed({ keeper }: { keeper: Keeper }) {
    return (
        <span className="flex items-center gap-2 text-[12.5px] font-medium text-fg">
            <KeeperMark keeper={keeper} size={16} />
            {keeper.name}
        </span>
    );
}

const LIMITS_TOO =
    'Limits on tries, such as wrong passwords, and locks are part of the cache, so they start again too.';

/** What happens at the move, for each of the three. */
const moves: Record<RedisPlace, (to: Keeper, name: string) => string[]> = {
    cache: (to) => [
        'The cache starts empty, so the first pages are a little slower.',
        LIMITS_TOO,
        `If ${to.name} had the cache before, older saved answers can come back until their time ends.`,
    ],
    queue: () => [
        'Sokmo counts the jobs once more before the change. If one came in, nothing changes and you can try again.',
    ],
    sessions: (to, name) => [
        `Everybody who is signed in to ${name} has to sign in once more.`,
        ...(to.name === 'Redis' ? ['When Redis is full, it can drop sign-ins. Those people sign in again.'] : []),
    ],
};

/** Who does the new jobs after the queue moved. */
const workersWords = (to: Keeper, unwatched: string | null, site: RedisSite) =>
    unwatched === null
        ? `New jobs go to ${to.name}, and the workers look for them there.`
        : unwatchedWords(unwatched, site);

const nouns: Record<RedisPlace, string> = { cache: 'the cache', queue: 'the queue', sessions: 'sign-ins' };

function Move({
    place: at,
    dialog,
    page,
    site,
}: {
    place: RedisPlace;
    dialog: RedisDialog;
} & Pick<Props, 'page' | 'site'>) {
    const { busy, error, save, forget } = useRedisSave(site.id);
    const { other } = sidesOf(page, at, site);
    const places = { ...page.places, [at]: !page.places[at] };
    const yours = yourLines(linesFor(page, places));
    const blocked = at === 'queue' && page.queue_blocked;
    const close = () => {
        forget();
        dialog.close();
    };
    return (
        <Dialog
            open={dialog.open}
            onClose={close}
            locked={busy}
            title={`Move ${nouns[at]} to ${other.name}?`}
            description="The app restarts for a moment. If it does not work afterwards, the old settings go back by themselves."
        >
            <ul className="grid list-disc gap-2 pl-4 text-[12.5px] leading-[18px] text-pretty text-fg-2">
                {[
                    ...(at === 'queue' ? [blocked || workersWords(other, page.unwatched, site)] : []),
                    ...moves[at](other, site.name),
                    ...(at === 'queue' && page.horizon && !page.places.queue ? [horizonWords(site)] : []),
                ].map((line) => (
                    <li key={line}>{line}</li>
                ))}
            </ul>
            {yours.length > 0 && <Lines lines={yours} />}
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy}>
                <Button
                    loading={busy}
                    loadingText="Moving"
                    disabled={Boolean(blocked)}
                    data-autofocus
                    onClick={() =>
                        save(
                            {
                                kind: 'move',
                                redis: dialog.redis,
                                places: { [at]: places[at] },
                                replaces: yours.map(({ key }) => key),
                            },
                            close,
                        )
                    }
                >
                    Move to {other.name}
                </Button>
            </ActionBar>
        </Dialog>
    );
}
