import { useMemo, useState, type ReactNode } from 'react';

import { Card } from '@/components/Card';
import { TableToggle } from '@/components/charts/ChartTable';
import { Icon, type IconSource } from '@/components/Icon';
import { Shield, Warning } from '@/components/icons';
import { Time } from '@/components/Time';
import { enoughNights, lastNight, nightNote, nightsWithout } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { formatBytes, plural } from '@/lib/format';
import type { Safety } from '@/lib/safety';
import type { Backup } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

import { NightStrip } from './NightStrip';
import { SafeFacts } from './Safe';

type Tone = 'ok' | 'warn' | 'bad' | 'plain';

const looks: Record<Tone, { tile: string; icon: IconSource }> = {
    ok: { tile: 'border-success-line bg-subtle text-success-fg', icon: Shield },
    warn: { tile: 'border-attention-line bg-attention-muted text-attention-fg', icon: Warning },
    bad: { tile: 'border-danger-line bg-danger-muted text-danger-fg', icon: Warning },
    plain: { tile: 'border-line-strong bg-subtle text-fg-2', icon: 'history' },
};

interface Words {
    tone: Tone;
    title: string;
    text: ReactNode;
}

interface Gap {
    title: string;
    /** The same beside another problem. */
    also: string;
    why: string | null;
    missed: boolean;
}

/** What there is to say about the last nights when they have no copy. */
function gapOf({ plan, nights, rows }: SiteBackups): Gap | null {
    const states = nights.map((night) => night.state);
    const without = nightsWithout(states);
    if (without === 0) {
        if (!plan?.failing && plan?.state !== 'problem') return null;
        return { title: 'New copies fail', also: 'New copies fail too', why: rows[0]?.error ?? null, missed: false };
    }
    const last = nights[lastNight(states)];
    const more = { why: nightNote(last), missed: last.state === 'missed' };
    if (without > 1) {
        const time = plural(without, 'night');
        return { title: `No copy for ${time}`, also: `There is no copy for ${time} either`, ...more };
    }
    const title = `The copy of last night ${last.state === 'failed' ? 'failed' : 'was missed'}`;
    return { title, also: `${title} too`, ...more };
}

/** The first sentence of the page, and the one that says why or what to do. */
function wordsOf(safety: Safety, backups: SiteBackups): Words {
    const { plan, tests, last_good } = backups;
    const on = plan !== null && plan.every !== 'off';
    const newest = last_good && (
        <>
            The newest copy is from <Time at={last_good.started_at ?? last_good.created_at} mode="near" />.
        </>
    );
    const gap = gapOf(backups);
    const ask = !backups.can_start && 'Ask a deployer or admin of this team to make one now.';
    switch (safety) {
        case 'other':
            return { tone: 'bad', title: 'These copies are of another database', text: backups.other_database };
        case 'missing':
            return {
                tone: gap?.missed ? 'warn' : 'bad',
                title: gap?.title ?? 'New copies fail',
                text: (
                    <>
                        {gap?.why} {newest} {ask}
                    </>
                ),
            };
        case 'broken': {
            const older = tests.failed?.of_last_good === false;
            const untested = older && last_good?.tested_at === null;
            return {
                tone: 'bad',
                title: older ? 'The last copy that was tested does not open' : 'The copy does not open',
                text: (
                    <>
                        {older ? (
                            <>
                                The copy from <Time at={tests.failed?.backup_at} mode="near" /> did not restore
                                {untested && ', and nobody opened the newest one yet'}.
                            </>
                        ) : (
                            'It was sent, but it did not restore.'
                        )}{' '}
                        {gap && (
                            <>
                                {gap.also}
                                {tests.passed === null && ', so perhaps no copy works'}. {gap.why} {ask}{' '}
                            </>
                        )}
                        {!on ? (
                            'Make a new copy and test that one.'
                        ) : tests.next_at ? (
                            <>
                                Sokmo opens the newest copy {!untested && 'again '}
                                <Time at={tests.next_at} mode="near" />.
                            </>
                        ) : (
                            'Sokmo opens the next copy by itself.'
                        )}{' '}
                        {!gap && 'Do not rely on it yet.'}
                    </>
                ),
            };
        }
        case 'outside':
            return {
                tone: 'warn',
                title: 'Sokmo cannot reach the copy',
                text: 'Its storage connection was removed. Connect the bucket again, or make a new copy.',
            };
        case 'key':
            return {
                tone: 'warn',
                title: 'Almost safe: download your backup key',
                text: backups.can_download_key
                    ? 'Only this key opens the copies. If this panel is lost, nobody can open them without your file.'
                    : 'Only this key opens the copies. Ask the owner of this team to open Backups and download it.',
            };
        case 'unopened':
            return {
                tone: 'plain',
                title: 'Copied, not opened yet',
                text: tests.running ? (
                    'Sokmo restores it into a database of its own now, to see that it works.'
                ) : tests.refused || tests.last ? (
                    // The restore test below says why.
                    'Sokmo could not open it, so nobody knows if it restores.'
                ) : on && tests.next_at ? (
                    <>
                        Sokmo restores it to see that it works <Time at={tests.next_at} mode="near" />.
                    </>
                ) : (
                    'Nobody knows if it restores. Press Test now to see that it works.'
                ),
            };
        case 'overdue':
            return {
                tone: 'warn',
                title: 'Almost safe: no copy was opened lately',
                text: 'New copies come, but none was restored for more than 3 weeks.',
            };
        case 'unplanned':
            return {
                tone: 'warn',
                title: 'Almost safe: no new copies come',
                text: <>{newest} Turn on daily backups, so that there is always a fresh one.</>,
            };
        default:
            return {
                tone: 'ok',
                title: 'Your database is safe',
                text: <>{newest} Sokmo opened one and counted its tables.</>,
            };
    }
}

/** Is the data of this site safe? The answer first, then the three facts and the nights behind it. */
export function StateCard({
    safety,
    backups,
    known,
    actions,
    missing,
    byHand,
    test,
    onOpen,
}: {
    safety: Safety;
    backups: SiteBackups;
    known: Backup[];
    actions: ReactNode;
    /** The button for the fact that is missing. */
    missing: ReactNode;
    /** Opens the way to restore a copy that Sokmo cannot bring back itself. */
    byHand: ReactNode;
    test: ReactNode;
    onOpen: (id: string) => void;
}) {
    const [table, setTable] = useState(false);
    const { plan, last_good, rows } = backups;
    const { tone, title, text } = wordsOf(safety, backups);
    const { tile, icon } = looks[tone];
    // A copy that is no longer in the list cannot be opened.
    const nights = useMemo(
        () =>
            backups.nights.map((night) =>
                known.some(({ id }) => id === night.backup_id) ? night : { ...night, backup_id: null },
            ),
        [backups.nights, known],
    );
    const running = rows.find(({ status }) => status === 'running');
    const keeps =
        plan?.keeps_old === 'restore_test'
            ? 'Until a restore test works, Sokmo deletes no old copies.'
            : plan?.keeps_old === 'backup'
              ? plan.state === 'good' && plan.storage_name
                  ? // The newest copy is in another place, and the schedule brings none.
                    `Until a new copy reaches ${plan.storage_name}, Sokmo deletes no old ones.`
                  : 'Until a new copy works, Sokmo deletes no old ones.'
              : null;
    return (
        <Card
            as="section"
            aria-labelledby="safety-title"
            className={cn('flex flex-col', tone === 'bad' && 'border-danger-line')}
        >
            <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-3 px-4 py-4 sm:px-5">
                <div className="flex min-w-0 flex-[1_1_20rem] gap-3.5">
                    <span
                        aria-hidden="true"
                        className={cn('grid size-11 shrink-0 place-items-center rounded-[11px] border', tile)}
                    >
                        <Icon name={icon} size={20} />
                    </span>
                    <div className="flex min-w-0 flex-col gap-1" role="status">
                        <h2 id="safety-title" className="text-[14px] leading-5 font-medium text-pretty text-fg">
                            {title}
                        </h2>
                        <p className="text-[12.5px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-fg-2">
                            {text}
                        </p>
                        {keeps && <p className="text-[12.5px] leading-relaxed text-fg-muted">{keeps}</p>}
                        {running && (
                            <p className="nums text-[12.5px] leading-relaxed text-fg-muted">
                                A new copy is on its way
                                {running.bytes !== null && `, ${formatBytes(running.bytes)} so far`}.
                            </p>
                        )}
                    </div>
                </div>
                <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
                    {actions}
                    {missing}
                </div>
            </div>
            {last_good && <SafeFacts backups={backups} />}
            {byHand}
            {enoughNights(nights.map((night) => night.state)) && (
                <div className="flex flex-col gap-1 border-t border-line px-4 py-4 sm:px-5">
                    <div className="flex items-center justify-between gap-3">
                        <h3 className="text-[12px] text-fg-muted">Last {nights.length} nights</h3>
                        <TableToggle on={table} onChange={setTable} />
                    </div>
                    <NightStrip nights={nights} table={table} onOpen={onOpen} />
                </div>
            )}
            {test}
        </Card>
    );
}
