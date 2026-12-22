import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import type { Outage } from '@/types/models';

/** "I am on it", or the way back. While somebody is on it, no second channel is told. */
export function Reaction({ outage }: { outage: Outage }) {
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
            size="sm"
            variant={taken ? 'default' : 'primary'}
            loading={busy}
            loadingText="Saving…"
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

/** Across the top of a site's page while it is down. */
export function OutageBanner({ outage, canReact }: { outage: Outage; canReact: boolean }) {
    return (
        <Banner
            tone={outage.reacted_at ? 'warn' : 'bad'}
            icon="alert"
            title="This site is down."
            meta={
                <>
                    went down <Time at={outage.since} />
                </>
            }
            actions={canReact && <Reaction outage={outage} />}
        >
            <span className="text-fg-2">
                <Who outage={outage} />
            </span>
        </Banner>
    );
}

/** Everything that is down now, on the Notifications page. */
export function DownNow({ outages, canReact }: { outages: Outage[]; canReact: boolean }) {
    return (
        <Card as="section" aria-labelledby="down-now-title">
            <CardHeader
                id="down-now-title"
                title="Down now"
                icon="alert"
                description="Press “I am on it” so Sokmo tells nobody else."
            />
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
                                <StatusChip tone={outage.reacted_at ? 'warn' : 'bad'}>
                                    {outage.kind === 'site' ? 'site down' : 'server down'}
                                </StatusChip>
                            </span>
                            <span className="text-[12px] text-fg-muted">
                                Went down <Time at={outage.since} />. <Who outage={outage} />
                            </span>
                        </span>
                        {canReact && <Reaction outage={outage} />}
                    </li>
                ))}
            </ul>
        </Card>
    );
}
