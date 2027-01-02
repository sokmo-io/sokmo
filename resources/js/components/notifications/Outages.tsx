import { tile } from '@/components/Tile';
import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { PhoneList } from '@/components/Phone';
import { StatusPill } from '@/components/Badge';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import type { Outage } from '@/types/models';

const downWords = { site: 'Site down', server: 'Server down', database: 'Database stopped' } as const;

/** It answered at the last check. Without a check since, nobody knows how it is now. */
function look(outage: Outage) {
    if (outage.unchecked) return { tone: 'neutral', chip: 'Not checked', short: 'Not checked now' } as const;
    if (outage.answers_since) return { tone: 'ok', chip: 'Answers again', short: 'Answers again' } as const;
    return { tone: outage.reacted_at ? 'warn' : 'bad', chip: downWords[outage.kind], short: null } as const;
}

const phoneTone = {
    ok: 'bg-success-muted text-success-fg',
    neutral: 'bg-raised text-fg-muted',
    warn: 'bg-attention-muted text-attention-fg',
    bad: 'bg-danger-muted text-danger-fg',
};

/** "I am on it", or the way back. While somebody is on it, no second channel is told. */
export function Reaction({
    outage,
    quiet = false,
    size = 'sm',
}: {
    outage: Outage;
    quiet?: boolean;
    size?: 'sm' | 'md';
}) {
    const [busy, setBusy] = useState(false);
    const taken = Boolean(outage.reacted_at);

    function send() {
        const url = `/outages/${outage.id}/reaction`;
        const options = {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
        };
        if (taken) {
            router.delete(url, options);
        } else {
            router.post(url, {}, options);
        }
    }

    return (
        <Button
            size={size}
            variant={taken || quiet ? 'default' : 'primary'}
            loading={busy}
            loadingText="Saving"
            onClick={send}
            aria-label={taken ? `Nobody is on ${outage.name}` : `I am on it: ${outage.name}`}
        >
            {taken ? 'Undo' : 'I am on it'}
        </Button>
    );
}

/** Who is on it, as a sentence. */
export function Who({ outage }: { outage: Outage }) {
    if (!outage.reacted_at) return <>Nobody is on it yet.</>;
    return (
        <>
            {outage.reacted_by ?? 'Somebody'} is on it, <Time at={outage.reacted_at} />.
        </>
    );
}

/** Since when, and how often when it comes and goes. */
export function WentDown({ outage }: { outage: Outage }) {
    const times = outage.times ?? 1;
    return (
        <>
            Went down <Time at={outage.since} />
            {times > 1 && `, ${formatNumber(times)} times so far`}.
        </>
    );
}

/** Everything that is down now, on the Notifications page. */
export function DownNow({ outages, canReact }: { outages: Outage[]; canReact: boolean }) {
    const roomy = useRoomy();
    const allAnswer = outages.every((outage) => outage.answers_since && !outage.unchecked);
    return (
        <Card as="section" aria-labelledby="down-now-title">
            <CardHeader
                id="down-now-title"
                title={allAnswer ? 'Answers again' : 'Down now'}
                icon="alert"
                description="Press “I am on it” so Sokmo tells nobody else."
            />
            {!roomy ? (
                <PhoneList rows={outages} noun="outage">
                    {(outage) => <PhoneOutage key={outage.id} outage={outage} canReact={canReact} />}
                </PhoneList>
            ) : (
                <ul className="flex flex-col px-2 pb-2">
                    {outages.map((outage) => (
                        <li
                            key={outage.id}
                            className="relative flex flex-wrap items-center gap-x-3 gap-y-2 rounded-md px-2 py-2.5 [&+&]:before:absolute [&+&]:before:inset-x-2 [&+&]:before:top-0 [&+&]:before:h-px [&+&]:before:bg-line"
                        >
                            <span className="flex min-w-0 flex-[1_1_200px] flex-col gap-0.5">
                                <span className="flex flex-wrap items-center gap-2">
                                    <Link
                                        href={outage.url}
                                        className="inline-flex min-w-0 items-center text-[12.5px] font-semibold [overflow-wrap:anywhere] hover:text-accent-fg hover:underline pointer-coarse:min-h-11"
                                    >
                                        {outage.name}
                                    </Link>
                                    <StatusPill tone={look(outage).tone}>{look(outage).chip}</StatusPill>
                                </span>
                                <span className="text-[12px] text-fg-muted">
                                    {outage.unchecked
                                        ? 'It answered at the last check. '
                                        : outage.answers_since && 'Making sure that it stays. '}
                                    <WentDown outage={outage} /> <Who outage={outage} />
                                </span>
                            </span>
                            {canReact && <Reaction outage={outage} />}
                        </li>
                    ))}
                </ul>
            )}
        </Card>
    );
}

/** Two lines: what is down and since when. A press opens the site or the server, and the button stays in reach. */
function PhoneOutage({ outage, canReact }: { outage: Outage; canReact: boolean }) {
    return (
        <li className="relative flex min-h-14 items-center gap-3 px-4 py-2.5 active:bg-hover">
            <span className={cn(tile.sm, phoneTone[look(outage).tone])}>
                <Icon name={outage.kind} size={16} />
                {!outage.answers_since && <span className="sr-only">{downWords[outage.kind]}</span>}
            </span>
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <Link
                    href={outage.url}
                    className="stretch-link text-[14px] leading-5 font-medium [overflow-wrap:anywhere] text-fg"
                >
                    {outage.name}
                </Link>
                <span className="text-[12px] leading-[18px] [overflow-wrap:anywhere] text-fg-muted">
                    {look(outage).short ?? <Time at={outage.since} />} · <Who outage={outage} />
                </span>
            </span>
            {canReact && (
                <span className="relative z-[1] shrink-0">
                    <Reaction outage={outage} />
                </span>
            )}
        </li>
    );
}
