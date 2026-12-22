import { router, useForm, usePage } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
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
                    {gone ? (
                        <ForgetServer server={server} sites={sites} disabled={databases > 0} />
                    ) : (
                        <RemoveServerButton server={server} disabled={sites.length > 0 || databases > 0} />
                    )}
                </div>
            </div>
        </Card>
    );
}

/** Takes the server off the panel, after a dialog that says the machine keeps running. */
export function RemoveServerButton({ server, disabled }: { server: ServerDetail; disabled: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function remove() {
        router.delete(`/servers/${server.id}`, {
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t remove the server.'),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <div className="flex flex-col items-start gap-2.5">
            <FormAlert title="Couldn’t remove it" messages={[error, pageErrors?.server]} />
            <ConfirmButton
                icon="server"
                variant="danger"
                disabled={disabled}
                question={`Remove ${server.name} from Sokmo?`}
                description={
                    <>
                        <span className="block">
                            Sokmo forgets this server: its setup steps, metrics and the SSH key it made for it.
                        </span>
                        {server.droplet?.may_still_run && (
                            <strong className="mt-2 block prose-width font-medium text-fg">
                                This does not delete the droplet. DigitalOcean bills you until you delete it there.
                            </strong>
                        )}
                        {server.droplet && !server.droplet.may_still_run ? (
                            <span className="mt-2 block">There is no droplet, so nothing is left to pay for.</span>
                        ) : (
                            <span className="mt-2 block prose-width">
                                The server itself keeps running, and its root account still accepts that key. Delete the
                                server at its provider, or remove the key from root’s authorized_keys, if you are done
                                with it.
                            </span>
                        )}
                    </>
                }
                confirmLabel="Remove server"
                busyLabel="Removing…"
                onConfirm={remove}
                busy={busy}
            >
                Remove server
            </ConfirmButton>
        </div>
    );
}

const NAMED_SITES = 5;

/** Takes a server that stopped answering off the panel, together with its sites. */
function ForgetServer({ server, sites, disabled }: { server: ServerDetail; sites: SiteUnit[]; disabled: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [open, setOpen] = useState(false);
    const form = useForm({ confirmation: '' });
    const errors = form.errors as Record<string, string | undefined>;
    const confirmed = form.data.confirmation === server.name;

    function close() {
        setOpen(false);
        form.reset();
        form.clearErrors();
    }
    function submit(event: FormEvent) {
        event.preventDefault();
        if (!confirmed || form.processing) return;
        form.delete(`/servers/${server.id}`);
    }

    return (
        <div className="flex flex-col items-start gap-2.5">
            {!open && <FormAlert title="Couldn’t remove it" messages={[pageErrors?.server]} />}
            <Button variant="danger" disabled={disabled} onClick={() => setOpen(true)}>
                Remove server
            </Button>
            <Dialog
                open={open}
                locked={form.processing}
                onClose={close}
                title={`Remove ${server.name} from Sokmo?`}
                description="Only the records in Sokmo go. If this server still runs, its sites, databases and keys stay on it."
            >
                <form
                    className="grid gap-3 text-ui [overflow-wrap:anywhere]"
                    onSubmit={submit}
                    aria-busy={form.processing}
                >
                    {sites.length > 0 && (
                        <div>
                            <p>{plural(sites.length, 'site')} on this server will go too, with all history:</p>
                            <ul className="mt-1 list-disc space-y-1 pl-4">
                                {sites.slice(0, NAMED_SITES).map((site) => (
                                    <li key={site.id}>{site.domain}</li>
                                ))}
                                {sites.length > NAMED_SITES && (
                                    <li>and {plural(sites.length - NAMED_SITES, 'other site')}</li>
                                )}
                            </ul>
                        </div>
                    )}
                    <Field label={`Type ${server.name} to confirm`}>
                        {({ id }) => (
                            <TextInput
                                id={id}
                                data-autofocus
                                value={form.data.confirmation}
                                autoComplete="off"
                                disabled={form.processing}
                                onChange={(event) => form.setData('confirmation', event.target.value)}
                            />
                        )}
                    </Field>
                    <FormAlert messages={[errors.confirmation, errors.server]} />
                    <ActionBar cancel={close} busy={form.processing}>
                        <Button
                            type="submit"
                            variant="destructive"
                            disabled={!confirmed || form.processing}
                            loading={form.processing}
                            loadingText="Removing…"
                        >
                            Remove server
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </div>
    );
}
