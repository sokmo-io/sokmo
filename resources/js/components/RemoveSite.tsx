import { useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { CheckboxCard } from '@/components/Checkbox';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { Cut, Line, Side, StepOf } from '@/components/RemovalPicture';
import { Time } from '@/components/Time';
import { formatBytes, formatList } from '@/lib/format';
import { asDraft, asWish, errorsOf, isWhole, type AnswerDraft } from '@/lib/visitors';
import type { SiteDetail } from '@/types/models';
import type { SiteShowPageProps, VisitorSite } from '@/types/pages';

import { AnswerFlow } from './visitors/AnswerFlow';
import { whoSees } from './visitors/DefaultSite';
import { visitorAddress } from './visitors/VisitorsCard';

const suggested: AnswerDraft = { ...asDraft(null), answer: 'page' };

interface RemoveSiteProps {
    site: SiteDetail;
    database: SiteShowPageProps['database_choice'];
    databaseHost: SiteShowPageProps['database_host'];
    /** A second database, which a restore left. It goes or stays with the first. */
    databaseCopy?: SiteShowPageProps['database_copy'];
    access: SiteShowPageProps['ssh_access'];
}

type Step = 'picture' | 'instead' | 'type';

/**
 * Deletes a site in two steps: a picture of what goes and what stays, then its name typed. A site that
 * visitors without a site see has one more between them: what they see instead.
 */
export function RemoveSite({
    site,
    database,
    databaseHost,
    databaseCopy,
    access,
    insteadSites,
}: RemoveSiteProps & { insteadSites?: VisitorSite[] | null }) {
    const [open, setOpen] = useState(false);
    const [step, setStep] = useState<Step>('picture');
    const typing = step === 'type';
    const answers = site.server_unreachable ? [] : (site.default_for ?? []);
    const steps: Step[] = answers.length > 0 ? ['picture', 'instead', 'type'] : ['picture', 'type'];
    const at = steps.indexOf(step);
    const [instead, setInstead] = useState<AnswerDraft>(suggested);
    /** The second database that the picture showed. */
    const [seenCopy, setSeenCopy] = useState<string | null>(null);
    const form = useForm({ confirmation: '', drop_database: false });
    const confirmed = form.data.confirmation === site.name;
    const errors: Record<string, string> = form.errors;
    const asked = errorsOf(errors, 'instead');
    const error = errors.confirmation ?? errors.drop_database ?? asked.answer;

    function close() {
        setOpen(false);
        setStep('picture');
        setInstead(suggested);
        form.reset();
        form.clearErrors();
    }
    function submit(event: FormEvent) {
        event.preventDefault();
        if (form.processing) return;
        if (!typing) {
            if (step === 'picture') {
                setSeenCopy(databaseCopy?.name ?? null);
                form.clearErrors();
            }
            setStep(steps[at + 1]);
            return;
        }
        if (!confirmed) return;
        form.clearErrors();
        form.transform((data) => ({
            ...data,
            ...(data.drop_database && seenCopy && { database_copy: seenCopy }),
            ...(answers.length > 0 && { instead: asWish(instead) }),
        }));
        form.delete('/sites/' + site.id, {
            onSuccess: close,
            onError: (errors) => {
                if (Object.keys(errors).some((key) => key.startsWith('instead.'))) setStep('instead');
                // What goes with the site is no longer what the picture showed.
                else if (errors.drop_database) setStep('picture');
            },
            onNetworkError: () => {
                form.setError('confirmation', 'Connection lost. Check the site before retrying.');
                return false;
            },
            onHttpException: () => {
                form.setError('confirmation', 'Could not confirm removal. Reload the site to check its status.');
                return false;
            },
        });
    }

    return (
        <>
            <Button variant="danger" onClick={() => setOpen(true)}>
                {site.removal_error ? 'Retry deletion' : 'Delete site'}
            </Button>
            <Dialog
                open={open}
                locked={form.processing}
                onClose={close}
                title={<span className="[overflow-wrap:anywhere]">Delete {site.name}?</span>}
                description={<StepOf step={at + 1} of={steps.length} />}
                className="w-[min(600px,calc(100vw-2rem))]"
            >
                <form className="grid gap-4 text-ui" onSubmit={submit} aria-busy={form.processing}>
                    {typing ? (
                        <div key="type" className="grid gap-3 motion-safe:animate-fade-in">
                            <p className="text-pretty text-fg-muted">
                                {form.data.drop_database
                                    ? `The site, its files and its ${seenCopy ? 'two databases' : 'database'} are gone after this. `
                                    : 'The site is gone after this. '}
                                This cannot be undone.
                            </p>
                            <Field label={`Type ${site.name} to confirm`}>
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
                    ) : step === 'instead' ? (
                        <div key="instead" className="@container grid gap-3 motion-safe:animate-fade-in">
                            <p className="text-pretty text-fg-muted">
                                <span className="block font-medium text-fg">
                                    What do visitors without a site see instead?
                                </span>
                                {whoSees(answers, site.name)} now.
                            </p>
                            <AnswerFlow
                                question={answers[0]}
                                server={site.server_id ?? ''}
                                address={visitorAddress({ ip_address: site.server_ip ?? null }, answers[0])}
                                draft={instead}
                                sites={insteadSites ?? []}
                                errors={asked}
                                onChange={(draft) => {
                                    setInstead(draft);
                                    form.clearErrors();
                                }}
                            />
                        </div>
                    ) : (
                        <WhatGoes
                            key="picture"
                            site={site}
                            database={database}
                            databaseHost={databaseHost}
                            databaseCopy={databaseCopy}
                            access={access}
                            dropped={form.data.drop_database}
                            onDrop={(drop) => form.setData('drop_database', drop)}
                        />
                    )}
                    {form.processing ? (
                        <p role="status" className="text-fg-muted">
                            Removing site…{!site.server_unreachable && ' This may take several minutes.'}
                        </p>
                    ) : (
                        <FormAlert messages={[error]} />
                    )}
                    <ActionBar>
                        <Button
                            variant="default"
                            onClick={() => (at > 0 ? setStep(steps[at - 1]) : close())}
                            disabled={form.processing}
                            data-autofocus
                        >
                            {at > 0 ? 'Back' : 'Cancel'}
                        </Button>
                        <Button
                            type="submit"
                            variant={typing ? 'destructive' : 'danger'}
                            disabled={
                                (typing && !confirmed) || (step === 'instead' && !isWhole(instead)) || form.processing
                            }
                            loading={form.processing}
                            loadingText="Removing"
                        >
                            {!typing ? 'Continue' : error ? 'Retry deletion' : 'Delete site'}
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </>
    );
}

/** The site's parts on two sides of a cut line. The database moves over when it is to go too. */
function WhatGoes({
    site,
    database,
    databaseHost,
    databaseCopy,
    access,
    dropped,
    onDrop,
}: RemoveSiteProps & { dropped: boolean; onDrop: (drop: boolean) => void }) {
    const gone = Boolean(site.server_unreachable);
    const server = site.server_name ?? 'Its server';
    const hasDatabase = database === 'local' || database === 'server';
    const optional = hasDatabase && !gone && !databaseHost?.unreachable;
    const addresses = [site.domain, ...(site.aliases ?? []), ...(site.redirects ?? []), site.www_redirect_from].filter(
        (name): name is string => Boolean(name),
    );
    const shared = access?.shared_sites ?? [];
    const databaseAt = databaseHost?.name ?? server;
    const copy = hasDatabase && databaseCopy && (
        <Line icon="database">
            {databaseCopy.switched_at ? (
                <>
                    Its old database, kept since <Time at={databaseCopy.switched_at} mode="near" />
                </>
            ) : (
                <>
                    The database restored from the backup of <Time at={databaseCopy.backup_at} mode="near" />
                </>
            )}
            {databaseCopy.bytes !== null && `, ${formatBytes(databaseCopy.bytes)}`}
            <Path>{databaseCopy.name}</Path>
        </Line>
    );
    return (
        <div className="grid gap-3 motion-safe:animate-fade-in">
            <div className="grid sm:grid-cols-[minmax(0,1fr)_2.75rem_minmax(0,1fr)]">
                {gone ? (
                    <Side title="Sokmo forgets" icon="overview" going>
                        <Line icon="site">The site and its settings</Line>
                        <Line icon="history">Its deploys, checks and history</Line>
                    </Side>
                ) : (
                    <Side title="Deleted for good" icon="site" going>
                        <Line icon="folder">
                            All its files, also uploads{database === 'file' && ', its SQLite database'} and .env
                            <Path>{site.base_dir}</Path>
                        </Line>
                        <Line icon="worker">The app, its workers and scheduler</Line>
                        {access && shared.length === 0 && (
                            <Line icon="user">
                                The Linux user {access.user}
                                <Path>/home/{access.user}</Path>
                            </Line>
                        )}
                        <Line icon="history">Its deploys, checks and history</Line>
                        {dropped && <Line icon="database">Its database and database user</Line>}
                        {dropped && copy}
                    </Side>
                )}
                <Cut />
                <Side title={gone ? `Left on ${server}` : 'Stays'} icon="server">
                    {gone && <Line icon="folder">The site and its files, if the server still runs</Line>}
                    {hasDatabase && !dropped && (
                        <Line icon="database">
                            Its database on {databaseAt}
                            {databaseHost?.unreachable
                                ? ', which does not answer now'
                                : (!gone || databaseHost) && ', with its login switched off'}
                        </Line>
                    )}
                    {!dropped && copy}
                    {hasDatabase && <Line icon="backup">Backups you already have</Line>}
                    <Line icon="domain">DNS records of {named(addresses)}</Line>
                    {!gone && shared.length > 0 && access && (
                        <Line icon="user">
                            The Linux user {access.user}, shared with {named(shared)}
                        </Line>
                    )}
                    {!gone && <Line icon="server">{server} and everything else on it</Line>}
                </Side>
            </div>
            {optional && (
                <CheckboxCard
                    tone="danger"
                    checked={dropped}
                    onCheckedChange={onDrop}
                    label={copy ? 'Also delete both databases' : 'Also delete the database'}
                    description={
                        dropped
                            ? `Every table and row on ${databaseAt} goes with the site.`
                            : `${copy ? 'They stay' : 'It stays'} on ${databaseAt} unless you choose this.`
                    }
                />
            )}
            {!gone && (
                <p className="flex items-start gap-2.5 rounded-md border border-attention-line bg-attention-muted px-3 py-2.5 text-[12.5px] leading-5 text-pretty text-fg">
                    <Icon name="backup" size={16} className="mt-0.5 shrink-0 text-attention-fg" />
                    <span>
                        Sokmo makes no backup of this now. Copy what you want to keep first.
                        {dropped &&
                            databaseCopy?.switched_at &&
                            ' What the app saved between the backup and the switch is only in the old database.'}
                    </span>
                </p>
            )}
        </div>
    );
}

const NAMED = 2;

function named(names: string[]): string {
    const others = names.length - NAMED;
    return others > 1 ? `${names.slice(0, NAMED).join(', ')} and ${others} others` : formatList(names);
}

function Path({ children }: { children: React.ReactNode }) {
    return <code className="block font-mono text-meta text-fg-muted">{children}</code>;
}
