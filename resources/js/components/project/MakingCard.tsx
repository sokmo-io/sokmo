import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { Elapsed } from '@/components/deploy/Elapsed';
import { Dialog } from '@/components/Dialog';
import { DigitalOceanToken } from '@/components/DigitalOceanToken';
import { FormAlert } from '@/components/FormAlert';
import { BrandMark, PartMark, partName } from '@/components/icons/Chips';
import { PlaceName } from '@/components/icons/Flag';
import { PairCard } from '@/components/ServerPair';
import { SimilarDroplet, type Again } from '@/components/SimilarDroplet';
import { StepBar, StepIcon } from '@/components/Steps';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatDuration, plural } from '@/lib/format';
import { placeOf } from '@/lib/places';
import { stepStatusLabel } from '@/lib/status';
import type { MakingPair, MakingServer, MakingStep } from '@/types/making';
import type { ProjectServer } from '@/types/pages';

import type { Commands } from './commands';
import { OwnPill, OwnServer } from './OwnServer';
import { placeInLife, stopped } from './pairLook';
import { CutName, Level } from './ServerParts';

/** One of the two servers: its steps while it is made, and then what is on it. */
export function MakingCard({
    pair,
    servers,
    role,
    settled,
    manage,
    commands,
}: {
    pair: MakingPair;
    servers: ProjectServer[];
    role: 'app' | 'database';
    settled: boolean;
    manage: boolean;
    commands: Commands;
}) {
    const server = pair[role];
    const known = servers.find(({ id }) => id === server.id);
    const words = role === 'app' ? 'App server' : 'Database server';
    const bad = stopped(pair, role);
    const { steps } = server;
    const left = steps.findIndex((step) => step.status !== 'ok');
    const done = left < 0 ? steps.length : left;
    // The step after the finished ones may run or not: nobody knows.
    const unclear = role === 'database' && pair.unclear;
    const waiting = steps.filter((step) => step.status === 'pending').length;
    const place = placeOf(server.provider, server.region);
    const title = (
        <Link
            href={`/servers/${server.id}`}
            title={server.name}
            className="stretch-link font-mono font-medium hover:underline"
        >
            <CutName name={server.name} />
        </Link>
    );

    // One that was in Sokmo before: what is on it tells more than how it got there.
    const here = !server.droplet && placeInLife(server) === 'ready' && !bad;
    const old = here && (server.sites > 0 || !server.connection?.checks?.length);
    if (settled || old) {
        const kind = role === 'app' ? server.web_server : pair.kind;
        return (
            <PairCard
                role={role}
                label={`${server.name}, ${words.toLowerCase()}`}
                title={title}
                aside={!settled && <OwnPill server={server} />}
                text={
                    <>
                        {words}
                        {place && (
                            <>
                                <span aria-hidden="true">·</span>
                                <PlaceName place={place} />
                            </>
                        )}
                    </>
                }
            >
                <div className="grid grid-cols-2 gap-4 px-4 pb-4">
                    <Level what="Memory" use={known?.memory ?? null} />
                    <Level what="Storage" use={known?.storage ?? null} />
                </div>
                <div className="flex min-h-16 items-center gap-3.5 border-t border-line px-4">
                    <span aria-hidden="true" className="grid w-9 shrink-0 place-items-center">
                        {role === 'app' ? (
                            <BrandMark name={kind} size={kind === 'caddy' ? 28 : 24} />
                        ) : (
                            <PartMark part={kind} size={24} />
                        )}
                    </span>
                    <span className="grid min-w-0 flex-1">
                        <span className="text-[13px] leading-[18px] font-medium text-fg">
                            {partName(kind)}
                            {role === 'database' && ` ${pair.version}`}
                        </span>
                        <span className="text-[12px] leading-4 text-fg-muted">
                            {role === 'database'
                                ? pair.unclear
                                    ? 'Not known yet'
                                    : 'Ready for its database'
                                : server.sites > 0
                                  ? `${plural(server.sites, 'site')} on it`
                                  : 'Ready for your first site'}
                        </span>
                    </span>
                    {!server.droplet && (
                        <span className="font-mono text-[12px] text-fg-muted max-[359px]:hidden">
                            {server.ip_address}
                        </span>
                    )}
                </div>
            </PairCard>
        );
    }

    if (!server.droplet && !bad) {
        return (
            <PairCard
                role={role}
                bad={placeInLife(server) === 'check'}
                label={`${server.name}, ${words.toLowerCase()}`}
                title={title}
                text={words}
                aside={<OwnPill server={server} />}
            >
                <OwnServer pair={pair} role={role} commands={commands} manage={manage} />
            </PairCard>
        );
    }

    return (
        <PairCard
            role={role}
            bad={bad}
            label={`${server.name}, ${words.toLowerCase()}`}
            title={title}
            text={words}
            aside={
                <span className="shrink-0 font-mono text-[12px] text-fg-muted tabular-nums">
                    {unclear ? done : Math.min(done + 1, steps.length)} of {steps.length}
                </span>
            }
        >
            <StepBar total={steps.length} done={done} failed={bad} waits={unclear} className="px-4 pb-3.5" />
            {bad && <Stopped pair={pair} role={role} manage={manage} />}
            <ul className="border-t border-line py-[7px]">
                {done > 0 && (
                    <li className={cn(stepRow, 'text-fg md:hidden')}>
                        <StepIcon state="ok" />
                        {plural(done, 'step')} done
                    </li>
                )}
                {steps.map((step) => (
                    <Step key={step.label} step={step} stopped={bad} />
                ))}
                {bad && waiting > 0 && (
                    <li className={cn(stepRow, 'text-fg-muted md:hidden')}>
                        <StepIcon state="pending" />
                        {plural(waiting, 'step')} to go
                    </li>
                )}
            </ul>
        </PairCard>
    );
}

const stepRow = 'flex h-9 items-center gap-3 px-4 text-[12.5px] leading-[18px] md:h-8';

/** On a phone the finished ones stand together in one line, and so do the waiting ones of a server that stopped. */
function Step({ step, stopped }: { step: MakingStep; stopped: boolean }) {
    const running = step.status === 'running';
    return (
        <li
            className={cn(
                stepRow,
                step.status === 'ok' && 'text-fg max-md:hidden',
                running && 'text-info-fg',
                step.status === 'failed' && 'text-danger-fg',
                step.status === 'pending' && 'text-fg-muted',
                step.status === 'pending' && stopped && 'max-md:hidden',
            )}
        >
            <StepIcon state={step.status} />
            <span title={step.label} className="-my-1 min-w-0 flex-1 truncate py-1">
                {step.label}
                <span className="sr-only"> ({stepStatusLabel[step.status]})</span>
            </span>
            {running && step.started_at ? (
                <Ticking since={step.started_at} />
            ) : (
                step.duration_ms !== undefined && (
                    <span className="shrink-0 font-mono text-[11.5px] text-fg-muted">
                        {formatDuration(step.duration_ms)}
                    </span>
                )
            )}
        </li>
    );
}

function Ticking({ since }: { since: string }) {
    const now = useNow(1000);
    return <Elapsed since={Date.parse(since)} now={now} className="shrink-0 text-[11.5px]" />;
}

/** Why one server stopped, and what can be done about that one. The other is left alone. */
function Stopped({ pair, role, manage }: { pair: MakingPair; role: 'app' | 'database'; manage: boolean }) {
    const server: MakingServer = pair[role];
    const { failure } = server;
    const [busy, setBusy] = useState<Again | null>(null);
    const [error, setError] = useState('');
    const [replacing, setReplacing] = useState(false);
    const [saving, setSaving] = useState(false);
    const droplet = failure?.part === 'droplet';
    // Sokmo can only offer other settings while there is surely no droplet to pay for.
    const canChange = droplet && !failure.may_still_run && !failure.scopes;

    function retry(again: Again) {
        const [address, data] = !failure
            ? [`/server-pairs/${pair.id}/connection`, {}]
            : droplet
              ? [`/servers/${server.id}/droplet`, again]
              : [`/servers/${server.id}/provision`, { stay: true }];
        router.post(address, data, {
            preserveScroll: true,
            onStart: () => {
                setBusy(again);
                setError('');
            },
            onFinish: () => setBusy(null),
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t try again. Reload the page.'),
        });
    }

    const detail = failure ? failure.detail : pair.detail;
    return (
        <div className="grid gap-3 border-t border-danger-line bg-danger-muted px-4 py-3.5">
            <div role="alert" className="grid gap-1 text-[12.5px] leading-[18px] [overflow-wrap:anywhere]">
                <p className="font-medium text-fg">{failure ? failure.message : pair.message}</p>
                {detail &&
                    (droplet ? (
                        <p className="text-fg-2">
                            DigitalOcean says: <q>{detail}</q>
                        </p>
                    ) : (
                        <p className={cn('text-fg-2', (manage || !failure) && 'line-clamp-4 font-mono text-[11.5px]')}>
                            {detail}
                        </p>
                    ))}
                {droplet && failure.similar === null && (
                    <p className="text-fg-2">
                        {failure.may_still_run
                            ? 'There may be a droplet, so look at DigitalOcean too.'
                            : 'There is no droplet, so DigitalOcean bills nothing for it.'}
                    </p>
                )}
            </div>
            <FormAlert title="That didn’t work" messages={[error]} />
            {manage && (
                <div className="flex flex-wrap gap-2">
                    {failure?.scopes && <Button onClick={() => setReplacing(true)}>Replace token</Button>}
                    {failure && failure.similar !== null ? (
                        <SimilarDroplet droplet={failure.similar} busy={busy} answer={retry} />
                    ) : (
                        <Button
                            variant={failure?.scopes ? 'default' : 'primary'}
                            loading={busy !== null}
                            loadingText="Trying"
                            onClick={() => retry({})}
                        >
                            Try again
                        </Button>
                    )}
                    {canChange && (
                        <Button variant="default" href={`/servers/create/digitalocean?replaces=${server.id}`}>
                            Change settings
                        </Button>
                    )}
                    {droplet && failure.may_still_run && failure.url && (
                        <Button variant="default" external newTab href={failure.url}>
                            Open DigitalOcean
                        </Button>
                    )}
                    {!droplet && (
                        <Button variant="default" href={`/servers/${server.id}`}>
                            Open the server
                        </Button>
                    )}
                </div>
            )}
            {failure?.scopes && (
                <Dialog
                    open={replacing}
                    onClose={() => setReplacing(false)}
                    locked={saving}
                    className="w-[min(600px,calc(100vw-2rem))]"
                    title="Save a new DigitalOcean token"
                    description="Use a token of the same DigitalOcean account. Then try again."
                >
                    <DigitalOceanToken
                        scopes={failure.scopes}
                        label="Save token"
                        cancel={() => setReplacing(false)}
                        onDone={() => setReplacing(false)}
                        onBusy={setSaving}
                    />
                </Dialog>
            )}
        </div>
    );
}
