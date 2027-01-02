import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Terminal, Trash } from '@/components/icons';
import { StatusMark } from '@/components/StatusLed';
import { formatList, plural } from '@/lib/format';
import { jobsInRedis, PLACES, sidesOf, unwatchedWords, type RedisSite } from '@/lib/redis';
import type { RedisNow, SiteRedis } from '@/types/redis';

import { useRedisDialog, type RedisDialog } from './useRedisDialog';
import { useRedisSave } from './useRedisSave';

/** The last row of the page: the way out. */
export function Bottom({
    page,
    now,
    site,
    canManage,
    locked,
    onInside,
}: {
    page: SiteRedis;
    now?: RedisNow | null;
    site: RedisSite;
    canManage: boolean;
    locked: boolean;
    /** Only while the page has the row that it opens. */
    onInside?: () => void;
}) {
    const removing = useRedisDialog(page);
    const jobs = jobsInRedis(page, now);
    if (!page.redis) return null;
    return (
        <div className="flex flex-wrap items-center justify-end gap-x-4 gap-y-2">
            {page.redis && canManage && (
                <div className="flex min-w-0 flex-wrap items-center justify-end gap-x-3 gap-y-1">
                    {(site.horizon || jobs > 0) && (
                        <span className="text-[12.5px] leading-[18px] text-fg-muted">
                            {site.horizon
                                ? 'Horizon needs Redis. Choose the usual workers in Settings first.'
                                : jobs === 1
                                  ? 'Wait for the last job to finish before removing Redis.'
                                  : `Wait for all ${plural(jobs, 'job')} to finish before removing Redis.`}
                        </span>
                    )}
                    <Button
                        variant="danger"
                        icon={Trash}
                        disabled={locked || jobs > 0 || site.horizon || Boolean(page.agent)}
                        aria-haspopup="dialog"
                        onClick={removing.ask}
                    >
                        Remove Redis
                    </Button>
                </div>
            )}
            {page.redis && (
                <Remove
                    {...{ page, now, site }}
                    dialog={removing}
                    onInside={
                        onInside &&
                        (() => {
                            removing.close();
                            onInside();
                        })
                    }
                />
            )}
        </div>
    );
}

function Remove({
    page,
    now,
    site,
    dialog,
    onInside,
}: {
    page: SiteRedis;
    now?: RedisNow | null;
    site: RedisSite;
    dialog: RedisDialog;
    onInside?: () => void;
}) {
    const { busy, error, save, forget } = useRedisSave(site.id);
    const close = () => {
        forget();
        dialog.close();
    };
    return (
        <Dialog open={dialog.open} onClose={close} locked={busy} title={`Remove Redis from ${site.name}?`}>
            <div className="grid gap-3 text-[13px] leading-[19px] text-pretty text-fg-2">
                {now?.status?.jobs === 0 && (
                    <p className="flex items-center gap-2">
                        <StatusMark tone="ok" />
                        No jobs are waiting in it.
                    </p>
                )}
                {page.connected && <GoesBack page={page} site={site} />}
                <p className="rounded-lg border border-danger-line bg-danger-muted px-3 py-2.5 text-fg">
                    <b className="font-semibold">Anything your app stored in Redis is deleted for good.</b> This
                    includes data of its own, like counters and who is online. Redis isn’t in backups.
                </p>
                <p>Copy anything you need before you remove Redis.</p>
            </div>
            {onInside && (
                <Button variant="invisible" icon={Terminal} className="-ml-2.5 self-start" onClick={onInside}>
                    Connect from my computer
                </Button>
            )}
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy} focusCancel>
                <Button
                    variant="destructive"
                    loading={busy}
                    loadingText="Removing"
                    onClick={() => save({ kind: 'remove', redis: dialog.redis }, close)}
                >
                    Remove Redis
                </Button>
            </ActionBar>
        </Dialog>
    );
}

/** Where the site keeps things afterwards. It leaves Redis before the server deletes it. */
function GoesBack({ page, site }: { page: SiteRedis; site: RedisSite }) {
    const words = { cache: 'the cache', queue: 'the queue', sessions: 'sign-ins' };
    const inside = PLACES.filter((place) => page.places[place]);
    if (!inside.length) return <p>{site.name} stops using it first, and restarts for a moment.</p>;
    const to = [...new Set(inside.map((place) => sidesOf(page, place, site).other.name))];
    return (
        <>
            <p>
                First Sokmo switches {formatList(inside.map((place) => words[place]))} back to {formatList(to)}, and{' '}
                {site.name} restarts for a moment.
                {page.places.sessions && ' Everybody who is signed in has to sign in once more.'}
            </p>
            {page.places.queue && (page.queue_blocked || page.unwatched !== null) && (
                <p className="text-attention-fg">{page.queue_blocked ?? unwatchedWords(page.unwatched ?? '', site)}</p>
            )}
        </>
    );
}
