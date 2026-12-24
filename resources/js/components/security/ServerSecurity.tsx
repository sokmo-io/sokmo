import { Link, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { FormAlert } from '@/components/FormAlert';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';
import { saySecurity } from '@/lib/security';
import { tabHref } from '@/lib/serverParts';
import type { ServerDetail } from '@/types/models';
import type { SecurityReport } from '@/types/security';

import { AcceptDialog, AcceptedCard } from './Accept';
import { SayLine } from './bits';
import { ChecksCard } from './Checks';
import { SecurityPictureCard } from './Picture';
import { ThingCard } from './Thing';

/** Asks the server again. The answer comes a few seconds later, and the page brings it by itself. */
export function CheckNow({ server, report }: { server: ServerDetail; report: SecurityReport }) {
    const [asking, setAsking] = useState(false);
    if (report.agent_needed) return null;
    return (
        <Button
            icon="refresh"
            variant="default"
            loading={asking || report.looking}
            onClick={() =>
                router.post(
                    `/servers/${server.id}/security/looks`,
                    {},
                    { preserveScroll: true, onStart: () => setAsking(true), onFinish: () => setAsking(false) },
                )
            }
        >
            Check now
        </Button>
    );
}

export function ServerSecurity({ server, report }: { server: ServerDetail; report: SecurityReport }) {
    const errors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [accepting, setAccepting] = useState<{ index: number; open: boolean } | null>(null);
    const only = ['security', 'security_count'];
    useLivePoll(report.looking, 3000, only);
    useLivePoll(!report.looking, 60_000, only, 'pause');
    const { detail } = report;
    const things = detail?.things ?? [];
    const quiet = detail?.checks.filter((check) => check.state !== 'look' && check.state !== 'accepted') ?? [];
    const some = things.length > 0;
    // Beside one thing or a long list, one of the two columns would be mostly empty.
    const beside = things.length > 1 && things.length <= 3;
    const failed = report.failed_at && !report.looking;
    const target = accepting && things[accepting.index];

    return (
        <>
            <SayLine say={saySecurity(report)}>
                {report.agent_needed && !report.looked_at && (
                    <>
                        {' '}
                        {server.ssh_user === 'sokmo' ? (
                            'Sokmo updates it by itself.'
                        ) : (
                            <>
                                <Link href={tabHref(server.id, 'access')} className="text-accent-fg hover:underline">
                                    Switch to the Sokmo agent
                                </Link>{' '}
                                first.
                            </>
                        )}
                    </>
                )}
                {failed && report.looked_at && (
                    <>
                        {' '}
                        <Time
                            at={report.failed_at}
                            mode="near"
                            prefix="The server did not answer "
                            className="whitespace-normal!"
                        />
                        .
                    </>
                )}
            </SayLine>
            <FormAlert title="Couldn’t do that" messages={[accepting?.open ? null : errors?.security]} />
            {detail && report.looked_at && (
                <>
                    <div
                        className={cn(
                            'grid gap-3.5',
                            beside && 'xl:grid-cols-[minmax(0,1fr)_344px] xl:has-[section>details[open]]:items-start',
                        )}
                    >
                        {some && (
                            <div className="flex min-w-0 flex-col gap-3.5 [&>article]:grow">
                                {things.map((thing, index) => (
                                    <ThingCard
                                        key={`${thing.kind}:${thing.items[0].subject}`}
                                        thing={thing}
                                        watched={report.watched_since}
                                        onAccept={() => setAccepting({ index, open: true })}
                                    />
                                ))}
                                {quiet.length > 0 && <ChecksCard checks={quiet} all={false} old={report.old} tiles />}
                            </div>
                        )}
                        <SecurityPictureCard
                            server={server}
                            report={report}
                            picture={detail.picture}
                            things={things}
                            beside={beside}
                        />
                    </div>
                    {detail.accepted.length > 0 && <AcceptedCard server={server.id} accepted={detail.accepted} />}
                    {!some && quiet.length > 0 && (
                        <ChecksCard checks={quiet} all={detail.accepted.length === 0} old={report.old} tiles={false} />
                    )}
                </>
            )}
            {target && (
                <AcceptDialog
                    key={`${target.kind}:${target.items.map((item) => item.subject).join()}`}
                    server={server.id}
                    target={{ thing: target }}
                    open={accepting.open}
                    onClose={() => setAccepting({ ...accepting, open: false })}
                />
            )}
        </>
    );
}
