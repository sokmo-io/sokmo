import { useForm, usePage } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { ProviderMark } from '@/components/icons/Chips';
import { Cut, Line, Side, StepOf } from '@/components/RemovalPicture';
import { plural } from '@/lib/format';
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
