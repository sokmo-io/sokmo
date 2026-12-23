import { useForm, usePage } from '@inertiajs/react';
import { useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { ProviderMark } from '@/components/icons/Chips';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { IconName } from '@/lib/status';
import type { ServerDetail, SiteUnit } from '@/types/models';

/** The last card of the settings: takes the server off the panel, or says what must go first. */
export function RemoveServer({
    server,
    sites,
    databases,
}: {
    server: ServerDetail;
    sites: SiteUnit[];
    /** Hosted for sites on other servers. */
    databases: number;
}) {
    const gone = Boolean(server.unreachable_since);
    return (
        <Card as="section" aria-labelledby="remove-server" className="border-danger-line/60">
            <div className="flex flex-wrap items-center gap-x-6 gap-y-3 px-4 py-3.5">
                <div className="flex min-w-0 flex-[1_1_320px] flex-col gap-0.5">
                    <h2 id="remove-server" className="scroll-mt-24 text-title text-fg">
                        Remove from Sokmo
                    </h2>
                    <p className="prose-width text-[12.5px] text-fg-muted">
                        {databases > 0
                            ? gone
                                ? 'Remove the sites that keep their database here first.'
                                : 'Move or remove the hosted databases first.'
                            : gone
                              ? 'This server does not answer. You can take it off the panel, with any sites on it.'
                              : sites.length > 0
                                ? `Move or remove its ${sites.length === 1 ? 'site' : plural(sites.length, 'site')} first.`
                                : 'Sokmo forgets the server, its setup record and metrics. The server itself keeps running until you delete it at its provider.'}
                    </p>
                </div>
                <div className="ml-auto">
                    <RemoveServerButton
                        server={server}
                        sites={gone ? sites : []}
                        disabled={databases > 0 || (!gone && sites.length > 0)}
                    />
                </div>
            </div>
        </Card>
    );
}

/**
 * Takes the server off the panel in two steps: a picture of what goes and what stays, then its name typed.
 * A draft that nothing is connected to has nothing to lose, and needs only the first.
 */
export function RemoveServerButton({
    server,
    sites = [],
    disabled,
}: {
    server: ServerDetail;
    /** Those that go with a server that stopped answering. */
    sites?: SiteUnit[];
    disabled: boolean;
}) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [open, setOpen] = useState(false);
    const [typing, setTyping] = useState(false);
    const form = useForm({ confirmation: '' });
    const errors = form.errors as Record<string, string | undefined>;
    const draft = server.status === 'waiting' && !server.droplet?.may_still_run;
    const last = draft || typing;
    const ready = draft || form.data.confirmation === server.name;

    function start() {
        form.reset();
        form.clearErrors();
        setTyping(false);
        setOpen(true);
    }
    function submit(event: FormEvent) {
        event.preventDefault();
        if (form.processing) return;
        if (!last) setTyping(true);
        else if (ready) form.delete(`/servers/${server.id}`);
    }

    return (
        <div className="flex flex-col items-start gap-2.5">
            {!open && <FormAlert title="Couldn’t remove it" messages={[pageErrors?.server]} />}
            <Button icon="server" variant="danger" disabled={disabled} onClick={start}>
                Remove server
            </Button>
            <Dialog
                open={open}
                locked={form.processing}
                onClose={() => setOpen(false)}
                title={`Remove ${server.name} from Sokmo?`}
                description={draft ? 'Nothing is connected to it yet.' : <StepOf step={typing ? 2 : 1} />}
                className="w-[min(580px,calc(100vw-2rem))]"
            >
                <form className="grid gap-4 text-ui" onSubmit={submit} aria-busy={form.processing}>
                    {typing ? (
                        <div key="type" className="grid gap-3 motion-safe:animate-fade-in">
                            <p className="text-pretty text-fg-muted">
                                {sites.length > 0
                                    ? `The server and ${plural(sites.length, 'site')} leave the panel, with all history. `
                                    : 'The server leaves the panel, with its history. '}
                                This cannot be undone.
                            </p>
                            <Field label={`Type ${server.name} to confirm`}>
                                {({ id }) => (
                                    <TextInput
                                        id={id}
                                        autoFocus
                                        mono
                                        value={form.data.confirmation}
                                        autoComplete="off"
                                        autoCapitalize="none"
                                        spellCheck={false}
                                        disabled={form.processing}
                                        onChange={(event) => form.setData('confirmation', event.target.value)}
                                    />
                                )}
                            </Field>
                        </div>
                    ) : (
                        <WhatGoes key="picture" server={server} sites={sites} draft={draft} />
                    )}
                    <FormAlert messages={[errors.confirmation, errors.server]} />
                    <ActionBar>
                        <Button
                            variant="default"
                            onClick={() => (typing ? setTyping(false) : setOpen(false))}
                            disabled={form.processing}
                            data-autofocus
                        >
                            {typing ? 'Back' : 'Cancel'}
                        </Button>
                        <Button
                            type="submit"
                            variant={last ? 'destructive' : 'danger'}
                            disabled={(last && !ready) || form.processing}
                            loading={form.processing}
                            loadingText="Removing…"
                        >
                            {last ? 'Remove server' : 'Continue'}
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </div>
    );
}

function StepOf({ step }: { step: 1 | 2 }) {
    return (
        <span className="flex items-center gap-2">
            <span aria-hidden="true" className="flex gap-1">
                {[1, 2].map((at) => (
                    <i
                        key={at}
                        className={cn(
                            'h-[3px] w-6 rounded-[2px] transition-colors duration-200',
                            at <= step ? 'bg-cell-bad' : 'bg-line-strong/50',
                        )}
                    />
                ))}
            </span>
            Step {step} of 2: {step === 1 ? 'see what goes' : 'confirm the name'}
        </span>
    );
}

const NAMED_SITES = 3;

/** Two boxes with a cut line between them: what Sokmo forgets, and the machine that stays as it is. */
function WhatGoes({ server, sites, draft }: { server: ServerDetail; sites: SiteUnit[]; draft: boolean }) {
    const gone = Boolean(server.unreachable_since);
    const droplet = server.droplet;
    const nowhere = Boolean(droplet) && !droplet?.may_still_run;
    const others = sites.length - NAMED_SITES;
    return (
        <div className="grid gap-3 motion-safe:animate-fade-in">
            <div className="grid sm:grid-cols-[minmax(0,1fr)_2.75rem_minmax(0,1fr)]">
                <Side title="Sokmo forgets" icon="overview" going>
                    <Line icon="history">{draft ? 'The install command' : 'Setup record, metrics and alerts'}</Line>
                    <Line icon="ssh-key">Its SSH key for this server</Line>
                    {sites.length > 0 && (
                        <Line icon="site">
                            {plural(sites.length, 'site')} with all history
                            <span className="block text-meta text-fg-muted">
                                {sites
                                    .slice(0, NAMED_SITES)
                                    .map((site) => site.domain)
                                    .join(', ')}
                                {others > 0 && ` and ${plural(others, 'other')}`}
                            </span>
                        </Line>
                    )}
                </Side>
                <Cut />
                {draft || nowhere ? (
                    <Side title="No server" icon="server">
                        <Line icon="price">
                            {nowhere ? 'There is no droplet, so nothing is left to pay for' : 'No machine is changed'}
                        </Line>
                    </Side>
                ) : (
                    <Side
                        title={gone ? 'The machine is left as it is' : 'The server keeps running'}
                        icon="server"
                        mark={<ProviderMark provider={server.provider} size={16} />}
                    >
                        <Line icon="disk">Everything on it stays{gone && ', also its sites and databases'}</Line>
                        <Line icon="ssh-key">It still accepts Sokmo’s key</Line>
                    </Side>
                )}
            </div>
            {!draft && !nowhere && (
                <p className="flex items-start gap-2.5 rounded-md border border-attention-line bg-attention-muted px-3 py-2.5 text-[12.5px] leading-5 text-pretty text-fg">
                    <Icon name="price" size={16} className="mt-0.5 shrink-0 text-attention-fg" />
                    <span>
                        {droplet?.may_still_run ? (
                            <>
                                This does not delete the droplet. DigitalOcean bills you until you{' '}
                                <a href={droplet.url} target="_blank" rel="noreferrer" className="underline">
                                    delete it there
                                </a>
                                .
                            </>
                        ) : (
                            'Done with it? Delete it at its provider too, or you may keep paying for it. To keep it, take Sokmo’s key off it.'
                        )}
                    </span>
                </p>
            )}
        </div>
    );
}

function Side({
    title,
    icon,
    mark,
    going = false,
    children,
}: {
    title: string;
    icon: IconName;
    mark?: ReactNode;
    going?: boolean;
    children: ReactNode;
}) {
    return (
        <section
            className={cn(
                'flex min-w-0 flex-col gap-2 rounded-md border px-3 py-3',
                going ? 'border-dashed border-danger-line bg-danger-muted' : 'border-line-strong bg-raised',
            )}
        >
            <h3 className="flex min-h-5 items-center gap-2 text-[12.5px] leading-4 font-semibold text-fg">
                {mark ?? <Icon name={icon} size={16} className="shrink-0 text-fg-2" />}
                {title}
            </h3>
            <ul className="grid gap-1.5">{children}</ul>
        </section>
    );
}

function Line({ icon, children }: { icon: IconName; children: ReactNode }) {
    return (
        <li className="flex items-start gap-2 text-[12.5px] leading-[18px] text-fg-2">
            <Icon name={icon} size={14} className="mt-0.5 shrink-0 text-fg-muted" />
            <span className="min-w-0 [overflow-wrap:anywhere]">{children}</span>
        </li>
    );
}

/** The connection that ends: beside each other a line across, on a phone a line down. */
function Cut() {
    return (
        <span aria-hidden="true" className="relative grid h-9 place-items-center sm:h-auto">
            <i className="absolute inset-y-0 left-1/2 w-0 border-l-2 border-dashed border-danger-line sm:inset-x-0 sm:inset-y-auto sm:top-1/2 sm:left-0 sm:w-auto sm:border-t-2 sm:border-l-0" />
            <span className="relative grid size-6 place-items-center rounded-full border border-danger-line bg-panel text-danger-fg">
                <svg viewBox="0 0 12 12" width="10" height="10" focusable="false">
                    <path d="m2.5 2.5 7 7m0-7-7 7" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
                </svg>
            </span>
        </span>
    );
}
