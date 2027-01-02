import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Choice } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Skeleton } from '@/components/Skeleton';
import { Unknown } from '@/components/Unknown';
import { cn } from '@/lib/cn';
import { formatMemory } from '@/lib/format';
import { isHigh, limitOf, type RedisSite } from '@/lib/redis';
import type { RedisNow, SiteRedis } from '@/types/redis';

import { useRedisDialog, type RedisDialog } from './useRedisDialog';
import { useRedisSave } from './useRedisSave';

const MIB = 1024 * 1024;

interface Props {
    page: SiteRedis;
    now?: RedisNow | null;
    site: RedisSite;
    canManage: boolean;
    /** Another change runs. */
    locked: boolean;
}

/** How full Redis is, and what happens at its limit. */
export function Memory({ page, now, site, canManage, locked }: Props) {
    const limit = limitOf(page, now);
    const used = now?.status?.running ? now.status.used_bytes : null;
    const high = isHigh(now);
    const share = used === null || used === undefined ? 0 : Math.min(100, (used / (limit * MIB)) * 100);
    return (
        <Card as="section" aria-labelledby="redis-memory" className="flex flex-col">
            <CardHeader id="redis-memory" title="Memory" icon="memory" />
            <div className="flex flex-1 flex-col gap-5 border-t border-line-muted p-4 pt-3">
                <div>
                    <p className="flex flex-wrap items-baseline gap-x-2 text-[12.5px] leading-[18px] text-fg-2">
                        <b
                            className={cn(
                                'nums text-[19px] leading-7 font-semibold tracking-[-0.03em] text-fg',
                                high && 'text-attention-fg',
                            )}
                        >
                            {now === undefined ? (
                                <Skeleton className="w-16" />
                            ) : used === null || used === undefined ? (
                                <Unknown />
                            ) : (
                                formatMemory(used)
                            )}
                        </b>
                        of {limit} MB used
                    </p>
                    <div
                        role="meter"
                        aria-label="Memory that Redis uses"
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={Math.round(share)}
                        className="mt-2 h-2 overflow-hidden rounded-[3px] bg-raised"
                    >
                        <i
                            className={cn(
                                'block h-full rounded-[3px]',
                                high ? 'bg-cell-warn' : 'bg-cell-ok',
                                share > 0 && 'min-w-[3px]',
                            )}
                            style={{ width: `${share}%` }}
                        />
                    </div>
                </div>
                <WhenFull />
            </div>
            <Limit {...{ page, site, canManage, locked, high, used, limit }} />
        </Card>
    );
}

/** What the server's settings do at the limit: only what has an end time can go. */
export function WhenFull({ title = true }: { title?: boolean }) {
    return (
        <div className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">
            {title && <h3 className="text-[13px] leading-5 font-medium text-fg">When Redis is full</h3>}
            <p>
                Redis drops items with an end time first, like saved answers, locks, and sign-ins if you keep them
                there. Jobs and items without an end time stay. If nothing can go, Redis refuses new jobs and new data.
            </p>
        </div>
    );
}

function Limit({
    page,
    site,
    canManage,
    locked,
    high,
    used,
    limit,
}: Omit<Props, 'now'> & { high: boolean; used?: number | null; limit: number }) {
    const dialog = useRedisDialog(page);
    const others = page.choices.filter((choice) => choice !== limit);
    const most = page.highest !== null && page.highest > limit ? page.highest : null;
    return (
        <div className="flex min-h-14 flex-wrap items-center justify-between gap-x-4 gap-y-3 border-t border-line-muted px-4 py-3">
            <p className="min-w-0 flex-[1_1_10rem] text-[12.5px] leading-[18px] text-fg-muted">
                {page.agent
                    ? 'The server needs a newer agent before the limit can change.'
                    : most
                      ? `Up to ${most} MB fits on ${site.server_name ?? 'the server'}.`
                      : `${site.server_name ?? 'The server'} has no room for more.`}
            </p>
            {canManage && !page.agent && others.length > 0 && (
                <Button
                    variant={high && most ? 'primary' : 'default'}
                    disabled={locked}
                    aria-haspopup="dialog"
                    onClick={dialog.ask}
                >
                    {high && most ? 'Raise limit' : 'Change limit'}
                </Button>
            )}
            <LimitDialog {...{ page, site, used, limit, dialog }} />
        </div>
    );
}

function LimitDialog({
    page,
    site,
    used,
    limit,
    dialog,
}: Pick<Props, 'page' | 'site'> & {
    used?: number | null;
    limit: number;
    dialog: RedisDialog;
}) {
    const others = page.choices.filter((choice) => choice !== limit);
    const next = others.find((choice) => choice > limit) ?? others.at(-1) ?? limit;
    const [chosen, setChosen] = useState<number | null>(null);
    const value = chosen ?? next;
    const { busy, error, save, forget } = useRedisSave(site.id);
    const close = () => {
        forget();
        setChosen(null);
        dialog.close();
    };
    return (
        <Dialog
            open={dialog.open}
            onClose={close}
            locked={busy}
            title="How much memory may Redis use?"
            description={`${used ? `It uses ${formatMemory(used)} of ${limit} MB now. ` : ''}Redis goes on running while the limit changes.`}
        >
            <Choice
                legend={`Limit on ${site.server_name ?? 'the server'}`}
                name="redis-limit"
                narrow
                autoFocus
                value={String(value)}
                onChange={(mb) => setChosen(Number(mb))}
                options={[...others, limit]
                    .sort((one, two) => one - two)
                    .map((mb) => ({
                        value: String(mb),
                        label: `${mb} MB`,
                        description: mb === limit ? 'Now' : undefined,
                        disabled: mb === limit,
                    }))}
            />
            {Boolean(used) && value * MIB < used! && (
                <p className="text-[12.5px] leading-[18px] text-attention-fg">
                    Redis holds more than this now, so it drops saved answers and other data with an end time.
                </p>
            )}
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy}>
                <Button
                    loading={busy}
                    loadingText="Saving"
                    disabled={value === limit}
                    onClick={() => save({ kind: 'limit', redis: dialog.redis, limit_mb: value }, close)}
                >
                    Save limit
                </Button>
            </ActionBar>
        </Dialog>
    );
}
