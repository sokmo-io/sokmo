import type { ReactNode } from 'react';

import { Card } from '@/components/Card';
import { Icon, type IconSource } from '@/components/Icon';
import { Check, Cloud, Minus } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { formatBytes, plural } from '@/lib/format';
import type { SiteBackups } from '@/types/pages';

import { Tile } from './Tile';

function Fact({
    icon,
    title,
    note,
    met,
    broken = false,
}: {
    icon: IconSource;
    title: string;
    note: ReactNode;
    met: boolean;
    broken?: boolean;
}) {
    return (
        <li className="flex min-w-0 items-center gap-4 px-4 py-3.5 sm:px-5">
            <Tile state={broken ? 'failed' : met ? 'ok' : 'wait'}>
                <Icon name={icon} size={20} />
            </Tile>
            <span className="flex min-w-0 flex-col gap-0.5">
                <span className="text-[13px] leading-5 font-medium text-fg">{title}</span>
                <span className="nums text-[12px] leading-4 [overflow-wrap:anywhere] text-fg-muted">{note}</span>
            </span>
        </li>
    );
}

/** The three things that make a copy safe. A missing one says so in its own place. */
export function SafeFacts({ backups }: { backups: SiteBackups }) {
    const { last_good, tests, backup_key } = backups;
    if (!last_good) return null;
    // An older copy that opened says nothing about a newer one that did not.
    const { passed, failed } = tests;
    return (
        <ul
            aria-label="What makes a copy safe"
            className="grid grid-cols-1 border-t border-line max-lg:divide-y max-lg:divide-line lg:grid-cols-3 lg:divide-x lg:divide-line"
        >
            <Fact
                icon={Cloud}
                met={last_good.storage !== null}
                title={last_good.storage === null ? 'Out of reach' : 'Outside your server'}
                note={
                    last_good.storage === null
                        ? 'Its connection was removed'
                        : `${last_good.bucket ?? last_good.storage}, ${formatBytes(last_good.bytes)}`
                }
            />
            <Fact
                icon="database"
                met={passed !== null}
                broken={failed !== null}
                title={
                    failed
                        ? failed.of_last_good
                            ? 'Does not open'
                            : 'The last test failed'
                        : passed
                          ? 'Opened and counted'
                          : 'Not opened yet'
                }
                note={
                    failed ? <Time at={failed.at} /> : passed ? <Time at={passed.at} /> : 'Nobody knows if it restores'
                }
            />
            <Fact
                icon="ssh-key"
                met={Boolean(backup_key?.downloaded_at)}
                title={backup_key?.downloaded_at ? 'Key downloaded' : 'Key not downloaded'}
                note={backup_key?.downloaded_at ? <Time at={backup_key.downloaded_at} /> : 'Only it opens the copies'}
            />
        </ul>
    );
}

function Part({
    picture,
    title,
    what,
    held,
    where,
}: {
    picture: ReactNode;
    title: string;
    what: string;
    held: boolean;
    where: string;
}) {
    return (
        <li
            className={cn(
                'flex min-w-0 flex-col gap-1.5 rounded-lg border px-3 py-3',
                held ? 'border-success-line bg-panel' : 'border-dashed border-line-strong',
            )}
        >
            <span className="flex items-center gap-2 text-[13px] leading-5 font-medium text-fg max-[359px]:gap-1.5 max-[359px]:text-[12px]">
                <span aria-hidden="true" className="grid h-5 min-w-5 shrink-0 place-items-center text-fg-2">
                    {picture}
                </span>
                {title}
            </span>
            <span
                className="nums line-clamp-2 text-[12px] leading-[17px] [overflow-wrap:anywhere] text-fg-muted"
                title={what}
            >
                {what}
            </span>
            <span
                className={cn(
                    'mt-auto flex items-center gap-2 pt-0.5 text-[12px] leading-5',
                    held ? 'text-success-fg' : 'text-fg-2',
                )}
            >
                <Icon name={held ? Check : Minus} size={12} strokeWidth={2} />
                {where}
            </span>
        </li>
    );
}

/** What a copy holds, and just as clearly what it does not. */
export function InTheCopy({ backups }: { backups: SiteBackups }) {
    const { last_good, tests, code } = backups;
    if (!last_good) return null;
    const { tested_tables: tables, tested_rows: rows } = last_good;
    // Another one that did not open says nothing about this one.
    const broken = tests.failed?.of_last_good === true;
    return (
        <section aria-labelledby="in-the-copy-title" className="flex flex-col gap-2.5">
            <h3 id="in-the-copy-title" className="px-0.5 text-title text-fg">
                What is in the copy
            </h3>
            <ul className="grid grid-cols-2 gap-2.5 md:grid-cols-4">
                <Part
                    picture={<PartMark part={last_good.program} size={18} />}
                    title="Database"
                    what={
                        broken
                            ? 'Not counted'
                            : tables !== null && rows !== null
                              ? `${plural(tables, 'table')} with ${plural(rows, 'row')}`
                              : // One copy a week is opened, so most are never counted.
                                tests.passed
                                ? 'This copy was not counted'
                                : 'Not counted yet'
                    }
                    held={!broken}
                    where={broken ? 'Does not open' : 'In the copy'}
                />
                <Part
                    picture={<Icon name="folder" size={18} />}
                    title="Uploaded files"
                    what="Pictures and documents"
                    held={false}
                    where="Not in it"
                />
                <Part
                    picture={<Icon name="env" size={18} />}
                    title=".env"
                    what="Passwords and keys of the app"
                    held={false}
                    where="Not in it"
                />
                <Part picture={<Icon name="git-branch" size={18} />} title="Code" what={code} held where="On GitHub" />
            </ul>
        </section>
    );
}

function Rule({ icon, title, note }: { icon: IconSource; title: ReactNode; note: ReactNode }) {
    return (
        <li className="flex min-w-0 gap-3">
            <Icon name={icon} size={16} className="mt-0.5 text-fg-muted" />
            <span className="flex min-w-0 flex-col gap-0.5">
                <span className="text-[13px] leading-5 font-medium text-fg">{title}</span>
                <span className="text-[12px] leading-4 text-pretty text-fg-muted">{note}</span>
            </span>
        </li>
    );
}

/** What happens by itself while the schedule is on. */
export function FromNowOn({ backups, change }: { backups: SiteBackups; change: ReactNode }) {
    const { plan, tests } = backups;
    if (!plan) return null;
    return (
        <Card as="section" aria-labelledby="from-now-on-title">
            <div className="flex min-h-12 items-center justify-between gap-3 border-b border-line px-4 py-2 sm:px-5">
                <h3 id="from-now-on-title" className="flex items-center gap-2 text-title text-fg">
                    <Icon name="scheduler" size={16} className="text-fg-2" />
                    From now on
                </h3>
                {change}
            </div>
            <ul className="grid grid-cols-2 gap-x-4 gap-y-4 px-4 py-4 sm:px-5 lg:grid-cols-4">
                <Rule
                    icon="history"
                    title="Next copy"
                    note={<Time at={plan.next_run_at} mode="near" fallback="soon" />}
                />
                <Rule
                    icon="backup"
                    title={plan.every === 'six_hours' ? 'Every 6 hours' : 'Every night'}
                    note={
                        plan.storage_name ? (
                            <span className="line-clamp-2 [overflow-wrap:anywhere]" title={`to ${plan.storage_name}`}>
                                to {plan.storage_name}
                            </span>
                        ) : (
                            'at a quiet time'
                        )
                    }
                />
                <Rule icon="clock" title={`Kept for ${plan.keep_days} days`} note="then the oldest goes" />
                <Rule
                    icon="health"
                    title="Opened every week"
                    note={
                        tests.next_at && !tests.running ? (
                            <>
                                next <Time at={tests.next_at} mode="near" />
                            </>
                        ) : (
                            'to see that it works'
                        )
                    }
                />
            </ul>
        </Card>
    );
}
