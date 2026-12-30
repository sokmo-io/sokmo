import type { ReactNode } from 'react';

import { Icon } from '@/components/Icon';
import { Time } from '@/components/Time';
import { lastNight, nightNote, nightsWithout, placeName, planPlace } from '@/lib/backups';
import { formatBytes, plural } from '@/lib/format';
import { refusedAdvice, refusedCopy } from '@/lib/refusedCopy';
import type { Safety } from '@/lib/safety';
import type { Backup } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

import { AnswerCard, type AnswerTone } from './AnswerCard';
import type { WayState } from './WayPicture';

interface Words {
    tone: AnswerTone;
    way: WayState;
    title: string;
    text?: ReactNode;
}

interface Gap {
    title: string;
    /** The same beside another problem. */
    also: string;
    why: string | null;
    missed: boolean;
}

/**
 * What storage said when it refuses new copies: backing up again only fails again. The own reason of a schedule
 * that fails counts first, whatever it is. Without one, the newest try that ended says it.
 */
function refusalOf({ plan, nights, rows, last_good }: SiteBackups) {
    // The card names the place of the newest copy, which can be another one.
    const refusal = (error: string | null, storage: string | null) => {
        const refused = refusedCopy(error);
        return refused && { ...refused, place: storage === last_good?.storage ? null : storage };
    };
    if (plan?.failing && plan.failing_because) return refusal(plan.failing_because, plan.storage_name);
    const newest = rows.find(({ status }) => !['queued', 'running', 'stopped'].includes(status));
    if (newest?.status === 'failed') return refusal(newest.error, newest.storage);
    const last = nights[lastNight(nights.map(({ state }) => state))];
    return last?.state === 'failed' ? refusal(last.reason, null) : null;
}

function Refused({ refusal, canManage }: { refusal: NonNullable<ReturnType<typeof refusalOf>>; canManage: boolean }) {
    return (
        <>
            The bucket {refusal.place && `of ${refusal.place} `}refused the copy. {refusedAdvice(canManage)}
            {refusal.detail && (
                <span className="mt-1 block text-[12px] leading-[18px] text-fg-muted">{refusal.detail}</span>
            )}
        </>
    );
}

/** Why Sokmo opens no copy, neither now nor by itself. */
function noTestWords({ tests, needs_agent }: SiteBackups): string | null {
    // The banner or the restore test says why.
    if (tests.unknown_restore || tests.refused) return 'Sokmo cannot test the newest one here.';
    return needs_agent && `Sokmo can test one once ${needs_agent.name} has the Sokmo agent.`;
}

/** What to do about copies that nobody opened. It names "Test now" only to who can press it. */
function testWords(backups: SiteBackups, toSee: string) {
    const { tests, can_start } = backups;
    if (tests.running) {
        return tests.running.waiting
            ? 'Sokmo opens the newest one as soon as the server is free.'
            : 'Sokmo opens the newest one now.';
    }
    const never = noTestWords(backups);
    if (never) return never;
    return can_start ? `Press Test now to see that ${toSee}.` : 'Ask a deployer or admin of this team to test one.';
}

/** What there is to say about the last nights when they have no copy. */
function gapOf({ plan, nights, rows }: SiteBackups): Gap | null {
    const states = nights.map((night) => night.state);
    const without = nightsWithout(states);
    if (without === 0) {
        if (!plan?.failing && plan?.state !== 'problem') return null;
        return {
            title: 'New copies fail',
            also: 'New copies fail too',
            why: plan?.failing_because ?? rows[0]?.error ?? null,
            missed: false,
        };
    }
    const last = nights[lastNight(states)];
    const own = plan?.failing ? plan.failing_because : null;
    const more = { why: own && own !== last.reason ? own : nightNote(last), missed: last.state === 'missed' };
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
    const gap = gapOf(backups);
    const refused = refusalOf(backups);
    const ask = !backups.can_start && 'Ask a deployer or admin of this team to make one now.';
    switch (safety) {
        case 'other':
            return {
                tone: 'bad',
                way: 'other',
                title: 'These copies are of another database',
                text: backups.other_database,
            };
        case 'missing':
            return {
                tone: gap?.missed ? 'warn' : 'bad',
                way: refused ? 'refused' : gap?.missed ? 'missed' : 'failed',
                title: gap?.title ?? 'New copies fail',
                text: refused ? (
                    <Refused refusal={refused} canManage={backups.can_manage} />
                ) : (
                    (gap?.why || ask) && (
                        <>
                            {gap?.why} {ask}
                        </>
                    )
                ),
            };
        case 'broken': {
            const older = tests.failed?.of_last_good === false;
            const untested = older && last_good?.tested_at === null;
            const never = noTestWords(backups);
            return {
                tone: 'bad',
                way: 'broken',
                title: older ? 'The last copy that was tested does not open' : 'The copy does not open',
                text: (
                    <>
                        {older && (
                            <>
                                The copy from <Time at={tests.failed?.backup_at} mode="near" /> did not restore
                                {untested && ', and nobody opened the newest one yet'}.{' '}
                            </>
                        )}
                        {gap && (
                            <>
                                {gap.also}
                                {tests.passed === null && ', so perhaps no copy works'}.{' '}
                                {!refused && (
                                    <>
                                        {gap.why} {ask}
                                    </>
                                )}{' '}
                            </>
                        )}
                        {!gap && 'Do not rely on it yet. '}
                        {!on && !never ? (
                            !refused && 'Make a new copy and test that one.'
                        ) : never ? (
                            never
                        ) : tests.next_at ? (
                            <>
                                Sokmo opens the newest copy {!untested && 'again '}
                                <Time at={tests.next_at} mode="near" />.
                            </>
                        ) : (
                            'Sokmo opens the next copy by itself.'
                        )}{' '}
                        {refused && (
                            <span className="mt-1 block">
                                <Refused refusal={refused} canManage={backups.can_manage} />
                            </span>
                        )}
                    </>
                ),
            };
        }
        case 'outside':
            return {
                tone: 'warn',
                way: 'outside',
                title: 'Sokmo cannot reach the copy',
                text: `Its storage connection was removed. ${
                    backups.can_manage
                        ? 'Connect the bucket again, or make a new copy.'
                        : 'Ask an admin or owner of this team to connect the bucket again.'
                }`,
            };
        case 'key':
            return {
                tone: 'warn',
                way: 'key',
                title: 'Almost safe: download your backup key',
                text: backups.can_download_key
                    ? 'Only this key opens the copies. If this panel is lost, nobody can open them without your file.'
                    : 'Only this key opens the copies. Ask the owner of this team to open Backups and download it.',
            };
        case 'unopened':
            return {
                tone: 'plain',
                way: tests.running && !tests.running.waiting ? 'opening' : 'unopened',
                title: 'Copied, not opened yet',
                text: tests.running ? (
                    'Sokmo restores it into a database of its own now, to see that it works.'
                ) : tests.refused || tests.last ? (
                    // The restore test below says why.
                    'Sokmo could not open it, so nobody knows if it restores.'
                ) : on && tests.next_at && !noTestWords(backups) ? (
                    <>
                        Sokmo restores it to see that it works <Time at={tests.next_at} mode="near" />.
                    </>
                ) : (
                    `Nobody knows if it restores. ${testWords(backups, 'it works')}`
                ),
            };
        case 'overdue':
            return {
                tone: 'warn',
                way: 'overdue',
                title: 'Almost safe: no copy was opened lately',
                text: `New copies come, but nobody knows if they restore. ${testWords(backups, 'they work')}`,
            };
        case 'unplanned': {
            const place = planPlace(backups);
            return {
                tone: 'warn',
                way: 'unplanned',
                title: 'Almost safe: no new copies come',
                text: backups.can_start
                    ? `Turn on daily backups, so that there is always a fresh one${place ? ` in ${placeName(place)}` : ''}.`
                    : 'Ask a deployer or admin of this team to turn on daily backups.',
            };
        }
        default:
            return { tone: 'ok', way: 'safe', title: 'Your database is backed up' };
    }
}

/** The one step that leads out of a state. In a state without a problem it is a new copy. */
export type Lead = 'none' | 'backup' | 'test' | 'key' | 'schedule' | 'storage' | 'environment';

export function leadOf(safety: Safety, backups: SiteBackups): Lead {
    const { tests, last_good, can_manage } = backups;
    const testable = !tests.running && !noTestWords(backups);
    // Without the key no copy can start, and one of another database helps nobody.
    if (safety !== 'other' && safety !== 'key' && refusalOf(backups)) return can_manage ? 'storage' : 'none';
    switch (safety) {
        case 'other':
            return 'environment';
        case 'key':
            return 'key';
        case 'outside':
            return can_manage ? 'storage' : 'backup';
        case 'unopened':
        case 'overdue':
            return testable ? 'test' : 'backup';
        case 'unplanned':
            return 'schedule';
        case 'broken':
            // Perhaps the newest one is fine: a test of it says so.
            return testable && tests.failed?.of_last_good === false && last_good?.tested_at === null
                ? 'test'
                : 'backup';
        default:
            return 'backup';
    }
}

/** Why somebody misses a button that others have. */
function roleWords({ can_start, can_manage, plan, nights }: SiteBackups): string | null {
    if (can_manage) return null;
    if (can_start) return 'An admin or owner of this team can restore a copy.';
    // Then the sentence above says whom to ask.
    if (nightsWithout(nights.map(({ state }) => state)) > 0 || plan?.failing) return null;
    return 'You can look at the copies. A deployer or admin makes a new one, an admin or owner restores one.';
}

/** Is the data of this site safe? The answer, the newest copy, and the way out when something is wrong. */
export function StateCard({
    safety,
    backups,
    copy,
    actions,
    test,
}: {
    safety: Safety;
    backups: SiteBackups;
    /** The newest good one. */
    copy: Backup;
    actions: ReactNode;
    test: ReactNode;
}) {
    const { tone, way, title, text } = wordsOf(safety, backups);
    const running = backups.rows.find(({ status }) => status === 'running');
    const role = roleWords(backups);
    // In the other states the sentence above has it, or something else comes first.
    const newer = ['missing', 'broken', 'other'].includes(safety) ? null : refusalOf(backups);
    const place = copy.bucket ?? copy.storage;
    return (
        <AnswerCard id="safety-title" tone={tone} way={way} title={title} actions={actions} below={test}>
            {text && <p>{text}</p>}
            <p className="nums">
                {safety !== 'safe' && 'Newest copy: '}
                <Time
                    at={copy.started_at ?? copy.created_at}
                    mode="near"
                    className={safety === 'safe' ? 'inline-block first-letter:uppercase' : undefined}
                />
                {`\u00a0· ${formatBytes(copy.bytes)}`}
            </p>
            {copy.storage !== null && (
                <p className="text-fg-muted">
                    Stored outside your server in{' '}
                    <span className="inline-block max-w-full font-medium text-fg-2">
                        <Icon name="backup" size={14} className="mr-1 inline-block align-[-2px]" />
                        {place}
                    </span>
                </p>
            )}
            {newer && (
                <p>
                    A newer copy failed. <Refused refusal={newer} canManage={backups.can_manage} />
                </p>
            )}
            {running && (
                <p className="nums text-fg-muted">
                    A new copy is on its way
                    {running.bytes !== null && `, ${formatBytes(running.bytes)} so far`}.
                </p>
            )}
            {role && <p className="text-fg-muted">{role}</p>}
        </AnswerCard>
    );
}
