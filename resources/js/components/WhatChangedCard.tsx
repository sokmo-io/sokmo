import { Link } from '@inertiajs/react';

import { Card, CardHeader } from '@/components/Card';
import { ChangeRow } from '@/components/ChangeRow';
import { Bars } from '@/components/charts';
import { Icon } from '@/components/Icon';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatTime, plural } from '@/lib/format';
import {
    apart,
    beforeIt,
    changeDetail,
    changeHref,
    changeIcon,
    changeStrip,
    nearestChange,
    type ChangeStrip,
} from '@/lib/whatChanged';
import type { HealthCheck, SiteAnswerTimes, SiteChange, WhatChanged } from '@/types/models';

const BLIND = 'It does not see what somebody changes on the server itself';

/** The checks as bars, and a mark where each change was. */
function Strip({ strip, nearest }: { strip: ChangeStrip; nearest: SiteChange | null }) {
    const roomy = useRoomy();
    const gap = roomy ? 3 : 2;
    return (
        <div className="border-b border-line-muted px-4 pt-3.5 pb-3">
            <div className={cn('relative', strip.marks.length > 0 && 'pb-8')}>
                <Bars
                    height={52}
                    gap={gap}
                    range={strip.range}
                    label={`Health checks, ${strip.range}`}
                    data={strip.bars}
                />
                {apart(strip.marks, roomy ? 0.05 : 0.1).map(({ change, at }) => (
                    <span
                        key={`${change.at}${change.what}`}
                        aria-hidden="true"
                        data-mark=""
                        className="pointer-events-none absolute inset-y-0 w-0"
                        style={{
                            left: `clamp(13px, calc((100% + ${gap}px) * ${at} - ${gap / 2}px), calc(100% - 13px))`,
                        }}
                    >
                        <i
                            className={cn(
                                'absolute top-0 bottom-[26px] -left-px w-0 border-l-2 sm:border-dashed',
                                change === nearest ? 'border-attention-fg' : 'border-fg-subtle',
                            )}
                        />
                        <span
                            className={cn(
                                'absolute bottom-0 -left-[13px] grid size-[26px] place-items-center rounded-full border',
                                change === nearest
                                    ? 'border-attention-line bg-attention-muted text-attention-fg'
                                    : 'border-line-strong bg-raised text-fg-2',
                            )}
                        >
                            <Icon name={changeIcon[change.kind]} size={14} />
                        </span>
                    </span>
                ))}
            </div>
            <p className="mt-1.5 nums flex justify-between text-[11px] text-fg-muted">
                <span>{formatTime(strip.ends[0])}</span>
                <span>now, {formatTime(strip.ends[1])}</span>
            </p>
        </div>
    );
}

/** What Sokmo knows that changed before the site went down. It says before, never because. */
export function WhatChangedCard({
    changed,
    siteId,
    pulse,
    day,
}: {
    changed: WhatChanged;
    siteId: string;
    pulse: HealthCheck[];
    day: SiteAnswerTimes;
}) {
    const { changes, more, since } = changed;
    const strip = changeStrip(changed, pulse, day);
    const nearest = nearestChange(changed);
    const span = `the ${plural(changed.hours / 24, 'day')} before`;
    return (
        <Card as="section" aria-labelledby="changed-title" className="flex flex-col">
            <CardHeader
                id="changed-title"
                title="What changed before it"
                icon="history"
                beside
                description={strip?.range}
            />
            {strip && <Strip strip={strip} nearest={nearest} />}
            {changes.length > 0 && (
                <ul className="divide-y divide-line-muted border-b border-line-muted">
                    {changes.map((change) => (
                        <li key={`${change.at}${change.what}`}>
                            <ChangeRow
                                icon={changeIcon[change.kind]}
                                when={beforeIt(change, since)}
                                title={change.what}
                                under={changeDetail(change)}
                                near={change === nearest}
                                href={changeHref(siteId, change)}
                            />
                        </li>
                    ))}
                </ul>
            )}
            <p className="px-4 py-3 text-[12px] leading-relaxed text-fg-muted">
                {changes.length === 0 && (
                    <b className="mb-0.5 block text-ui font-medium text-fg">Sokmo knows of no change in {span}.</b>
                )}
                {changes.length > 0 && more === 0 && `Sokmo knows of no other change in ${span}. `}
                {more > 0 && (
                    <>
                        {plural(more, 'older change')} in {span}{' '}
                        <Link href="/audit" className="text-accent-fg hover:underline">
                            in the diary
                        </Link>
                        .{' '}
                    </>
                )}
                {BLIND}
                {changed.sees_updates ? '.' : ', or updates that the server installs at night.'}
            </p>
        </Card>
    );
}
