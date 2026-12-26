import { router, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { CheckboxCard } from '@/components/Checkbox';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Cut, Line, Note, Side, StepOf } from '@/components/RemovalPicture';
import { Time } from '@/components/Time';
import { useShownBusy } from '@/hooks/useShownBusy';
import { formatBytes, formatList } from '@/lib/format';
import { asDraft, asWish, errorsOf, isWhole, type AnswerDraft } from '@/lib/visitors';
import type { AgreedCopy, SiteDetail } from '@/types/models';
import type { LoginElsewhere, SiteShowPageProps, VisitorSite } from '@/types/pages';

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
    /** The copies that only the server knows. The dialog asks for them when it opens. */
    otherCopies?: SiteShowPageProps['database_copies'];
    access: SiteShowPageProps['ssh_access'];
}

type Step = 'picture' | 'instead' | 'type';

interface Seen {
    forget: boolean;
    drop: boolean;
    copy: string | null;
    /** Every copy that it named, also the one of `copy`. */
    copies: AgreedCopy[];
    /** How many databases that is, with the one of the site. */
    count: number;
}

/** Sokmo closes the site's login on its database server, at once or when that one answers again. */
function closesLogin(
    database: RemoveSiteProps['database'],
    host: RemoveSiteProps['databaseHost'],
): host is NonNullable<RemoveSiteProps['databaseHost']> {
    return Boolean(database === 'server' && host);
}

/** The copy that the panel remembers, unless the server says that this one is not there. */
function remembered({ databaseCopy, otherCopies }: Pick<RemoveSiteProps, 'databaseCopy' | 'otherCopies'>) {
    return databaseCopy && (!otherCopies?.copies || otherCopies.known) ? databaseCopy : null;
}

const managed = (database: RemoveSiteProps['database']) => database === 'local' || database === 'server';

/**
 * Deletes a site in two steps: a picture of what goes and what stays, then its name typed. A site that
 * visitors without a site see has one more between them: what they see instead.
 */
export function RemoveSite({
    site,
    database,
    databaseHost,
    databaseCopy,
    otherCopies: answer,
    access,
    insteadSites,
}: RemoveSiteProps & { insteadSites?: VisitorSite[] | null }) {
    const [open, setOpen] = useState(false);
    const [step, setStep] = useState<Step>('picture');
    const typing = step === 'type';
    /** What the picture showed: that Sokmo only forgets the site, that its database goes, and which others. */
    const [seen, setSeen] = useState<Seen>({ forget: false, drop: false, copy: null, copies: [], count: 1 });
    const [asked, setAsked] = useState<'asking' | 'heard' | 'lost'>('heard');
    const asking = asked === 'asking';
    const saysAsking = useShownBusy(asking);
    // An answer from before says nothing about now.
    const lost = { copies: null, known: null, both: false, too_many: false };
    const otherCopies = asking ? undefined : asked === 'lost' ? lost : answer;
    const forget = step === 'picture' ? Boolean(site.server_unreachable) : seen.forget;
    /** The login on another server that the picture named. */
    const [logins, setLogins] = useState<LoginElsewhere[]>([]);
    const answers = forget ? [] : (site.default_for ?? []);
    const steps: Step[] = answers.length > 0 ? ['picture', 'instead', 'type'] : ['picture', 'type'];
    const at = steps.indexOf(step);
    const [instead, setInstead] = useState<AnswerDraft>(suggested);
    const form = useForm({ confirmation: '', drop_database: false });
    // Nobody can delete it on a server that does not answer, also when it was chosen before.
    const optional = managed(database) && !forget && !databaseHost?.unreachable;
    const offered = optional && !otherCopies?.too_many;
    const drop = step === 'picture' ? offered && form.data.drop_database : seen.drop;
    const confirmed = form.data.confirmation === site.name;
    const errors: Record<string, string> = form.errors;
    const insteadErrors = errorsOf(errors, 'instead');
    const error = errors.confirmation ?? errors.drop_database ?? errors.forget ?? errors.logins ?? insteadErrors.answer;

    function start() {
        setOpen(true);
        if (!optional) return;
        setAsked('asking');
        // The dialog itself says that nobody heard an answer.
        const lost = () => {
            setAsked('lost');
            return false;
        };
        router.reload({
            only: ['database_copies'],
            onNetworkError: lost,
            onHttpException: lost,
            onFinish: () => setAsked((now) => (now === 'asking' ? 'heard' : now)),
        });
    }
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
                if (asking && drop) return;
                const known = remembered({ databaseCopy, otherCopies });
                const others = (otherCopies?.copies ?? []).map(({ name, job }) => ({ name, job }));
                setSeen({
                    forget,
                    drop,
                    copy: databaseCopy?.name ?? null,
                    copies: [...(known?.made ?? []), ...others],
                    count: 1 + (known ? 1 : 0) + others.length,
                });
                setLogins(
                    closesLogin(database, databaseHost)
                        ? [{ site: site.id, domain: site.domain, server: databaseHost.name }]
                        : [],
                );
                form.clearErrors();
            }
            setStep(steps[at + 1]);
            return;
        }
        if (!confirmed) return;
        form.clearErrors();
        form.transform((data) => ({
            ...data,
            forget,
            logins,
            drop_database: drop,
            ...(drop && seen.copy && { database_copy: seen.copy }),
            ...(drop && { database_copies: seen.copies }),
            ...(answers.length > 0 && { instead: asWish(instead) }),
        }));
        form.delete('/sites/' + site.id, {
            onSuccess: close,
            onError: (errors) => {
                if (Object.keys(errors).some((key) => key.startsWith('instead.'))) setStep('instead');
                // What goes with the site is no longer what the picture showed.
                else if (errors.drop_database) {
                    setStep('picture');
                    start();
                } else if (errors.forget || errors.logins) {
                    form.reset();
                    setStep('picture');
                }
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
            <Button variant="danger" onClick={start}>
                {site.removal_error ? 'Retry deletion' : 'Delete site'}
            </Button>
            <Dialog
                open={open}
                locked={form.processing}
                onClose={close}
                title={<span className="[overflow-wrap:anywhere]">Delete {site.name}?</span>}
                description={<StepOf step={at + 1} of={steps.length} />}
                guide="delete-site"
                size="lg"
            >
                <form className="grid gap-4 text-ui" onSubmit={submit} aria-busy={form.processing}>
                    {typing ? (
                        <div key="type" className="grid gap-3 motion-safe:animate-fade-in">
                            <p className="text-pretty text-fg-muted">
                                {drop
                                    ? `The site, its files and its ${databases(seen.count)} are gone after this. `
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
                                errors={insteadErrors}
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
                            otherCopies={otherCopies}
                            access={access}
                            optional={offered}
                            dropped={drop}
                            onDrop={(drop) => form.setData('drop_database', drop)}
                        />
                    )}
                    {form.processing ? (
                        <p role="status" className="text-fg-muted">
                            Removing site…{!forget && ' This may take several minutes.'}
                        </p>
                    ) : (
                        <FormAlert messages={[error]} />
                    )}
                    <ActionBar>
                        {step === 'picture' && saysAsking && drop && (
                            <p role="status" className="mr-auto min-w-0 text-fg-muted">
                                Looking for copies
                            </p>
                        )}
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
                            loading={form.processing || (step === 'picture' && asking && drop)}
                            loadingText={form.processing ? 'Removing' : undefined}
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
    otherCopies,
    access,
    optional,
    dropped,
    onDrop,
}: RemoveSiteProps & {
    optional: boolean;
    dropped: boolean;
    onDrop: (drop: boolean) => void;
}) {
    const gone = Boolean(site.server_unreachable);
    const server = site.server_name ?? 'Its server';
    const hasDatabase = managed(database);
    const addresses = [site.domain, ...(site.aliases ?? []), ...(site.redirects ?? []), site.www_redirect_from].filter(
        (name): name is string => Boolean(name),
    );
    const shared = access?.shared_sites ?? [];
    const databaseAt = databaseHost?.name ?? server;
    /** The site itself may still run then. */
    const cutOff = gone && closesLogin(database, databaseHost);
    // Otherwise the list has what is there with its name.
    const known = remembered({ databaseCopy, otherCopies });
    const bytes = otherCopies?.known?.bytes ?? known?.bytes ?? null;
    const copy = hasDatabase && known && (
        <Line icon="database">
            {known.unsure ? (
                'A second database. Sokmo does not know which of these names it has'
            ) : known.switched_at ? (
                <>
                    Its old database, kept since <Time at={known.switched_at} mode="near" />
                </>
            ) : (
                <>
                    The database restored from the backup of <Time at={known.backup_at} mode="near" />
                </>
            )}
            {bytes !== null && `, ${formatBytes(bytes)}`}
            <Path>{known.name}</Path>
        </Line>
    );
    const others = (hasDatabase && !gone && otherCopies?.copies) || [];
    const count = 1 + (copy ? 1 : 0) + others.length;
    /** What the panel remembers has this name too. */
    const alike = (name: string) => Boolean(databaseCopy?.name.split(' or ').includes(name));
    const another = (name: string) => databaseCopy?.made.some((copy) => copy.name === name);
    const copies = (
        <>
            {copy}
            {others.map(({ name, bytes }) => (
                <Line key={name} icon="database">
                    {otherCopies?.both && alike(name)
                        ? 'A copy from a restore whose switch did not finish clearly'
                        : another(name)
                          ? 'Another copy, which has this name now'
                          : 'A copy that an earlier restore left'}
                    {bytes !== null && `, ${formatBytes(bytes)}`}
                    <Path>{name}</Path>
                </Line>
            ))}
        </>
    );
    return (
        <div className="grid gap-3 motion-safe:animate-fade-in">
            {cutOff && site.status === 'up' && (
                <Note icon="server">The site still answers. The server probably runs, and only SSH is blocked.</Note>
            )}
            <div className="grid sm:grid-cols-[minmax(0,1fr)_2.75rem_minmax(0,1fr)]">
                {gone ? (
                    <Side title="Sokmo forgets" icon="overview" going>
                        <Line icon="site">The site and its settings</Line>
                        <Line icon="history">Its deploys, checks and history</Line>
                        {cutOff && (
                            <Line icon="database">
                                Its database login on {databaseAt}. If the site still runs, it stops working.
                            </Line>
                        )}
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
                        {dropped && copies}
                    </Side>
                )}
                <Cut />
                <Side title={gone ? `Left on ${server}` : 'Stays'} icon="server">
                    {gone && <Line icon="folder">The site and its files, if the server still runs</Line>}
                    {hasDatabase && !dropped && (
                        <Line icon="database">
                            Its database on {databaseAt}
                            {databaseHost?.unreachable
                                ? ', which does not answer now. Sokmo closes its login when it does'
                                : (!gone || databaseHost) && ', with its login switched off'}
                        </Line>
                    )}
                    {!dropped && copies}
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
                    label={`Also delete ${count > 2 ? `all ${count} databases` : count === 2 ? 'both databases' : 'the database'}`}
                    description={
                        dropped
                            ? `Every table and row on ${databaseAt} goes with the site.`
                            : `${count > 1 ? 'They stay' : 'It stays'} on ${databaseAt} unless you choose this.`
                    }
                />
            )}
            {!gone && otherCopies?.too_many && (
                <Note icon="database">
                    Its database stays: it has more than 1,000 copies on {databaseAt}, and Sokmo deletes at most that
                    many at once. Delete some of them there first.
                </Note>
            )}
            {optional && dropped && otherCopies?.copies === null && (
                <Note icon="database">
                    {databaseAt} did not say whether earlier restores left other copies. When there is one, it deletes
                    nothing and Sokmo names it.
                </Note>
            )}
            {!gone && (
                <Note icon="backup">
                    Sokmo makes no backup of this now. Copy what you want to keep first.
                    {dropped &&
                        databaseCopy?.switched_at &&
                        ' What the app saved between the backup and the switch is only in the old database.'}
                </Note>
            )}
        </div>
    );
}

function databases(count: number): string {
    return count === 1 ? 'database' : `${count === 2 ? 'two' : count} databases`;
}

const NAMED = 2;

function named(names: string[]): string {
    const others = names.length - NAMED;
    return others > 1 ? `${names.slice(0, NAMED).join(', ')} and ${others} others` : formatList(names);
}

function Path({ children }: { children: React.ReactNode }) {
    return <code className="block font-mono text-meta text-fg-muted">{children}</code>;
}
