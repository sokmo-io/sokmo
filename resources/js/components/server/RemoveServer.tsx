import { Trash } from '@/components/icons';
import { useForm, usePage } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { ProviderMark } from '@/components/icons/Chips';
import { Cut, Line, Note, Side, StepOf } from '@/components/RemovalPicture';
import { plural } from '@/lib/format';
import type { ServerDetail, SiteUnit } from '@/types/models';
import type { LoginElsewhere } from '@/types/pages';

/** The last card of the settings: takes the server off the panel, or says what must go first. */
export function RemoveServer({
    server,
    sites,
    databases,
    logins,
}: {
    server: ServerDetail;
    sites: SiteUnit[];
    logins?: LoginElsewhere[];
    /** Hosted for sites on other servers. */
    databases: number;
}) {
    if (server.runs_panel) {
        return (
            <Card as="section">
                <CardHeader title="Remove from Sokmo" icon={Trash} under="The panel runs here." />
            </Card>
        );
    }
    const gone = Boolean(server.unreachable_since);
    return (
        <Card as="section" aria-labelledby="remove-server" className="border-danger-line/60">
            <CardHeader
                id="remove-server"
                title="Remove from Sokmo"
                icon={Trash}
                under={
                    <span className="block prose-width">
                        {databases > 0
                            ? gone
                                ? 'Remove the sites that keep their database here first.'
                                : 'Move or remove the hosted databases first.'
                            : gone
                              ? 'This server does not answer. You can take it off the panel, with any sites on it.'
                              : sites.length > 0
                                ? `Move or remove its ${sites.length === 1 ? 'site' : plural(sites.length, 'site')} first.`
                                : 'Sokmo forgets the server, its setup record and metrics. The server itself keeps running until you delete it at its provider.'}
                    </span>
                }
                actions={
                    <RemoveServerButton
                        server={server}
                        sites={gone ? sites : []}
                        logins={gone ? logins : []}
                        disabled={databases > 0 || (!gone && sites.length > 0)}
                    />
                }
            />
        </Card>
    );
}

/** The folders of sites that moved away. Half a row shows that the list goes on. */
function LeftBehind({ folders }: { folders: string[] }) {
    return (
        <Note icon="disk">
            Sites that moved may have left files, services and databases on this server. They stay there, and Sokmo no
            longer shows them.
            <span className="mt-2 block font-medium">{plural(folders.length, 'folder')}</span>
            <ul
                tabIndex={0}
                aria-label="Folders that stay"
                className="mt-1 grid max-h-[6.875rem] gap-1 overflow-y-auto overscroll-contain font-mono text-meta [overflow-wrap:anywhere]"
            >
                {folders.map((folder) => (
                    <li key={folder}>{folder}</li>
                ))}
            </ul>
        </Note>
    );
}

function emptyDraft(server: ServerDetail) {
    return server.status === 'waiting' && !server.droplet?.may_still_run && !server.installations?.length;
}

/**
 * Takes the server off the panel in two steps: a picture of what goes and what stays, then its name typed.
 * A draft that nothing is connected to has nothing to lose, and needs only the first.
 */
export function RemoveServerButton({
    server,
    sites = [],
    logins = [],
    disabled,
}: {
    server: ServerDetail;
    /** Those that go with a server that stopped answering. */
    sites?: SiteUnit[];
    /** Those of its sites on other servers, which Sokmo closes. */
    logins?: LoginElsewhere[];
    disabled: boolean;
}) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [open, setOpen] = useState(false);
    const [typing, setTyping] = useState(false);
    /** Those that the picture named. */
    const [seen, setSeen] = useState<{ logins: LoginElsewhere[]; installations?: string[] }>({ logins: [] });
    const form = useForm({ confirmation: '' });
    const errors = form.errors as Record<string, string | undefined>;
    const draft = emptyDraft(server);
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
        if (!last) {
            setSeen({ logins, installations: server.installations });
            form.clearErrors();
            setTyping(true);
            return;
        }
        if (!ready) return;
        form.transform((data) => ({ ...data, ...seen }));
        form.delete(`/servers/${server.id}`, {
            onError: (errors) => {
                if (!('logins' in errors || 'installations' in errors)) return;
                form.reset();
                setTyping(false);
            },
        });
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
                guide={!draft && 'leave-sokmo'}
                size="lg"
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
                        <WhatGoes key="picture" server={server} sites={sites} logins={logins} draft={draft} />
                    )}
                    <FormAlert messages={[errors.confirmation, errors.server, errors.logins, errors.installations]} />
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
                            loadingText="Removing"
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
function WhatGoes({
    server,
    sites,
    logins,
    draft,
}: {
    server: ServerDetail;
    sites: SiteUnit[];
    logins: LoginElsewhere[];
    draft: boolean;
}) {
    const gone = Boolean(server.unreachable_since);
    const droplet = server.droplet;
    const nowhere = Boolean(droplet) && !droplet?.may_still_run;
    const others = sites.length - NAMED_SITES;
    const answering = logins.length > 0 ? sites.filter((site) => site.status === 'up').length : 0;
    return (
        <div className="grid gap-3 motion-safe:animate-fade-in">
            {answering > 0 && (
                <Note icon="server">
                    {sites.length === 1
                        ? 'Its site still answers.'
                        : `${answering} of its sites still ${answering === 1 ? 'answers' : 'answer'}.`}{' '}
                    The server probably runs, and only SSH is blocked.
                </Note>
            )}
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
                    {logins.length > 0 && <Logins logins={logins} />}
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
                        <Line icon="disk">
                            {logins.length > 0
                                ? 'All files and databases on it stay'
                                : `Everything on it stays${gone ? ', also its sites and databases' : ''}`}
                        </Line>
                        <Line icon="ssh-key">It still accepts Sokmo’s key</Line>
                    </Side>
                )}
            </div>
            {Boolean(server.installations?.length) && <LeftBehind folders={server.installations ?? []} />}
            {!draft && !nowhere && (
                <Note icon="price">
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
                </Note>
            )}
        </div>
    );
}

/** The sites that lose their database, because it is on another server. */
function Logins({ logins }: { logins: LoginElsewhere[] }) {
    const [first] = logins;
    if (logins.length === 1) {
        return (
            <Line icon="database">
                {`The database login of ${first.domain} on ${first.server}. If the site still runs, it stops working.`}
            </Line>
        );
    }
    return (
        <Line icon="database">
            {`The database logins of ${plural(logins.length, 'site')}. If the sites still run, they stop working.`}
            {/* All of them: the request says that the person saw each one. */}
            <ul
                aria-label="Database logins"
                tabIndex={0}
                className="mt-1 max-h-[calc(4.5*18px)] overflow-y-auto overscroll-contain text-meta leading-[18px] text-fg-muted"
            >
                {logins.map((login) => (
                    <li key={login.site}>{`${login.domain} on ${login.server}`}</li>
                ))}
            </ul>
        </Line>
    );
}
