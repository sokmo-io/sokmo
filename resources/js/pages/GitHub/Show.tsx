import { router, usePage } from '@inertiajs/react';
import { useId, useMemo, useState, type ComponentProps, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { AnswerHead, Card, CardBody, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { StepButton, stepAction, useFirstRun } from '@/components/FirstRun';
import { Banner, FormAlert } from '@/components/FormAlert';
import { PushDestination } from '@/components/github/PushDestination';
import { Registration } from '@/components/github/Registration';
import { GuideLink } from '@/components/GuideLink';
import type { IconSource } from '@/components/Icon';
import { Plus, Webhook } from '@/components/icons';
import { PageHeader } from '@/components/PageHeader';
import { ShortList } from '@/components/ShortList';
import { Skeleton } from '@/components/Skeleton';
import { StepIcon } from '@/components/Steps';
import { IconTile } from '@/components/Tile';
import { FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { stepCopy } from '@/lib/firstRun';
import { plural } from '@/lib/format';
import type { GitHubConnection, GitHubShowPageProps } from '@/types/pages';

interface ManifestSummary {
    permissions: Array<[string, string]>;
    events: string[];
}

/** What the manifest asks GitHub for, to show before the user leaves for GitHub. */
function summarise(manifest: string): ManifestSummary | null {
    try {
        const data: unknown = JSON.parse(manifest);
        if (typeof data !== 'object' || data === null) {
            return null;
        }
        const record = data as {
            default_permissions?: unknown;
            default_events?: unknown;
        };
        const permissions =
            typeof record.default_permissions === 'object' && record.default_permissions !== null
                ? Object.entries(record.default_permissions as Record<string, unknown>).map(
                      ([name, level]): [string, string] => [name, String(level)],
                  )
                : [];
        const events = Array.isArray(record.default_events) ? record.default_events.map(String) : [];
        return { permissions, events };
    } catch {
        return null;
    }
}

export default function GitHubShow({
    app: registered,
    manifest,
    register_url,
    webhook_url,
    can_manage,
    organization,
    github,
    pushes,
}: GitHubShowPageProps) {
    const canManage = can_manage === true;
    const pageErrors = (usePage().props.errors ?? {}) as Record<string, string | undefined>;
    const flowErrors = [pageErrors.organization, pageErrors.state, pageErrors.code, pageErrors.installation_id];
    // What GitHub says now counts more than what the panel wrote down.
    const deleted = github?.state === 'deleted';
    const app = deleted ? null : registered;
    const installed = github && github.state !== 'unknown' ? github.state === 'installed' : app?.installed;
    const registration = { registerUrl: register_url, manifest, organization };

    return (
        <>
            <PageHeader
                title="GitHub"
                crumbs={[{ label: 'Connections', href: '/connections' }, { label: 'GitHub' }]}
                description="Connect it once, and a push to a site’s branch becomes a deploy."
            />
            <FormLayout aside={null}>
                <FormAlert title="GitHub didn’t finish connecting" messages={flowErrors} />
                {!canManage && (
                    <Banner tone="info" title="Read only">
                        Only team owners and admins can connect GitHub.
                    </Banner>
                )}
                {app && <PushDestination pushes={pushes} here={webhook_url} canManage={canManage} />}
                {app ? (
                    // Without an answer nobody knows whether the app is ready.
                    installed || github?.state === 'unknown' ? (
                        <Connected installUrl={app.install_url} github={github} canManage={canManage} pushes={pushes} />
                    ) : (
                        <Install name={app.name} url={canManage ? (app.install_url ?? app.html_url) : null} />
                    )
                ) : (
                    <Card as="section" aria-labelledby="connect-title">
                        <CardBody className="flex flex-col gap-4 pt-4">
                            {deleted ? (
                                <AnswerHead
                                    id="connect-title"
                                    title="The app was deleted on GitHub"
                                    tile={<IconTile icon="warning" tone="warn" />}
                                >
                                    <p className="text-[12.5px] text-fg-muted">
                                        Your sites stay online, but a push does not deploy any more.
                                    </p>
                                </AnswerHead>
                            ) : (
                                <AnswerHead id="connect-title" title="Connect GitHub" tile={<IconTile icon="github" />}>
                                    <p className="text-[12.5px] text-fg-muted">
                                        Sokmo gets a small app of its own, on the account that has your repositories.
                                    </p>
                                </AnswerHead>
                            )}
                            {canManage && (
                                <Registration {...registration}>
                                    {(leaving) => (
                                        <StepsFoot now={1}>
                                            <Button
                                                type="submit"
                                                icon="github"
                                                loading={leaving}
                                                loadingText="Opening GitHub"
                                            >
                                                {deleted ? 'Connect again' : 'Continue on GitHub'}
                                            </Button>
                                        </StepsFoot>
                                    )}
                                </Registration>
                            )}
                        </CardBody>
                    </Card>
                )}
                <Shared manifest={manifest} webhookUrl={webhook_url} app={app} github={github} />
                {app && canManage && <Replace name={app.name} registration={registration} />}
            </FormLayout>
        </>
    );
}

/** Another app in the place of a working one: a question first, also when somebody presses Enter in the field. */
function Replace({
    name,
    registration,
}: {
    name: string;
    registration: Omit<ComponentProps<typeof Registration>, 'children'>;
}) {
    const [asking, setAsking] = useState(false);
    return (
        <Fold icon="team" title="Use another account" under="Connect a different account or organization instead.">
            <p className="prose-width text-[12.5px] text-fg-muted">
                The new app takes the place of {name}. The old one stays on GitHub until you delete it there.
            </p>
            <Registration {...registration} ask={() => setAsking(true)}>
                {(leaving, register) => (
                    <>
                        <ActionBar>
                            <Button
                                type="submit"
                                icon="rollback"
                                variant="danger"
                                loading={leaving}
                                loadingText="Opening GitHub"
                                aria-haspopup="dialog"
                            >
                                Register a new app
                            </Button>
                        </ActionBar>
                        <Dialog
                            open={asking}
                            onClose={() => setAsking(false)}
                            title={`Replace ${name}?`}
                            description={`Sokmo forgets ${name} as soon as GitHub registers the new app. Pushes stop deploying until you choose the repositories of the new one.`}
                            icon="rollback"
                        >
                            <ActionBar cancel={() => setAsking(false)} focusCancel>
                                <Button
                                    variant="destructive"
                                    onClick={() => {
                                        setAsking(false);
                                        register();
                                    }}
                                >
                                    Register a new app
                                </Button>
                            </ActionBar>
                        </Dialog>
                    </>
                )}
            </Registration>
        </Fold>
    );
}

/** The two steps on GitHub, and the button of the one that is next. */
function StepsFoot({ now, children }: { now: 1 | 2; children: ReactNode }) {
    return (
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3 border-t border-line pt-4">
            <ol className="flex flex-wrap items-center gap-x-5 gap-y-2 text-[12.5px]">
                {['Create the app', 'Choose repositories'].map((step, index) => {
                    const done = index + 1 < now;
                    const current = index + 1 === now;
                    return (
                        <li
                            key={step}
                            aria-current={current ? 'step' : undefined}
                            className={cn('flex items-center gap-2', current ? 'text-fg' : 'text-fg-muted')}
                        >
                            <span
                                aria-hidden="true"
                                className={cn(
                                    'nums grid size-[22px] shrink-0 place-items-center rounded-full border text-[11px] font-medium',
                                    done
                                        ? 'border-transparent bg-success-muted'
                                        : current
                                          ? 'border-accent-line bg-accent-muted text-accent-fg'
                                          : 'border-line-strong text-fg-subtle',
                                )}
                            >
                                {done ? <StepIcon state="ok" size={12} /> : index + 1}
                            </span>
                            {step}
                            {done && <span className="sr-only">, done</span>}
                        </li>
                    );
                })}
            </ol>
            <ActionBar className="sm:w-auto">{children}</ActionBar>
        </div>
    );
}

function Install({ name, url }: { name: string; url?: string | null }) {
    return (
        <Card as="section" aria-labelledby="install-title">
            <CardBody className="flex flex-col gap-4 pt-4">
                <AnswerHead id="install-title" title="Choose the repositories" tile={<IconTile icon="github" />}>
                    <p className="text-[12.5px] text-fg-muted [overflow-wrap:anywhere]">
                        The app {name} is ready. GitHub asks which repositories Sokmo may read.
                    </p>
                </AnswerHead>
                {url && (
                    <StepsFoot now={2}>
                        <Button href={url} external icon="github">
                            Choose repositories
                        </Button>
                    </StepsFoot>
                )}
            </CardBody>
        </Card>
    );
}

function connectionHeading(silent: boolean, pushes: GitHubShowPageProps['pushes']) {
    if (silent) return { title: 'GitHub gave no answer', tile: <IconTile icon="github" /> };
    if (pushes?.state === 'elsewhere') return { title: 'Repository access', tile: <IconTile icon="github" /> };
    return { title: 'GitHub is connected', tile: <IconTile icon="badge-up" tone="ok" /> };
}

function Connected({
    pushes,
    installUrl,
    github,
    canManage,
}: {
    pushes: GitHubShowPageProps['pushes'];
    installUrl?: string | null;
    github?: GitHubConnection;
    canManage: boolean;
}) {
    const run = useFirstRun();
    const first = run?.steps.find((step) => step.key === run.next);
    // Such as a server, which a site needs first, or a first deploy that failed.
    const next = run && first?.allowed && stepAction(first) && stepCopy(first, run).action ? first : null;
    const found = github?.state === 'installed' ? github : null;
    const silent = github?.state === 'unknown';
    const none = found?.repositories.length === 0;
    // Without a name in GitHub's addresses there is no link of our own, but GitHub's page for it is there.
    const choose = canManage ? (installUrl ?? found?.settings_url) : null;
    const change = choose && (
        <Button href={choose} external icon="github" variant={none ? 'primary' : 'default'}>
            {none ? 'Choose repositories' : 'Change repositories'}
        </Button>
    );

    return (
        <Card as="section" aria-labelledby="connected-title">
            <AnswerHead
                id="connected-title"
                role="status"
                {...connectionHeading(silent, pushes)}
                className="p-4"
                aside={
                    !none &&
                    !silent &&
                    (next ? (
                        <StepButton step={next} run={run!} variant="primary" size="md" />
                    ) : (
                        <Button href="/sites/create" icon={Plus}>
                            Create a site
                        </Button>
                    ))
                }
            >
                <p className="text-[12.5px] text-fg-muted [overflow-wrap:anywhere]">
                    {found ? (
                        none ? (
                            `Sokmo may not read any repository of ${found.account} yet.`
                        ) : (
                            <>
                                Sokmo reads {plural(found.repositories.length, 'repository', 'repositories')} of{' '}
                                <span className="font-medium text-fg">{found.account}</span>.
                            </>
                        )
                    ) : github ? (
                        'Sokmo could not check the connection now. Your sites stay online.'
                    ) : (
                        <Skeleton className="w-48" />
                    )}
                </p>
            </AnswerHead>
            {!github && (
                <div role="status" className="border-t border-line">
                    <span className="sr-only">Loading repositories…</span>
                    {[40, 32, 48].map((width) => (
                        <div key={width} className="row-rule flex min-h-11 items-center px-4 text-[12.5px]">
                            <Skeleton className={{ 32: 'w-32', 40: 'w-40', 48: 'w-48' }[width]} />
                        </div>
                    ))}
                </div>
            )}
            {found && !none && (
                <div className="border-t border-line [&>[role=search]]:pt-3">
                    <ShortList
                        rows={found.repositories}
                        noun="repository"
                        nouns="repositories"
                        label="Repositories"
                        placeholder="Search repositories"
                        textOf={(repo) => [repo.full_name, '']}
                    >
                        {(repo) => (
                            <li
                                key={repo.full_name}
                                className="row-rule flex min-h-11 items-center justify-between gap-4 px-4 py-2 text-[12.5px]"
                            >
                                <span className="min-w-0 font-mono text-[12px] [overflow-wrap:anywhere]">
                                    {repo.full_name}
                                </span>
                                <span className="shrink-0 text-[12px] text-fg-muted">
                                    {repo.sites > 0 ? plural(repo.sites, 'site') : 'No site yet'}
                                </span>
                            </li>
                        )}
                    </ShortList>
                </div>
            )}
            {(change || silent) && (
                <ActionBar className="border-t border-line px-4 py-3">
                    {silent && <TryAgain />}
                    {change}
                </ActionBar>
            )}
        </Card>
    );
}

function TryAgain() {
    const [busy, setBusy] = useState(false);
    return (
        <Button
            variant="default"
            icon="refresh"
            loading={busy}
            onClick={() =>
                // All of it: somebody else can have connected another app meanwhile.
                router.reload({ onStart: () => setBusy(true), onFinish: () => setBusy(false) })
            }
        >
            Try again
        </Button>
    );
}

function Fold({
    icon,
    title,
    under,
    children,
}: {
    icon: IconSource;
    title: string;
    under: string;
    children: ReactNode;
}) {
    const [open, setOpen] = useState(false);
    const id = useId();
    return (
        <Card as="section" aria-labelledby={`${id}-title`}>
            <CardHeader
                id={`${id}-title`}
                icon={icon}
                title={title}
                under={under}
                toggle={{ open, onToggle: () => setOpen(!open), controls: id }}
            />
            <CardBody id={id} hidden={!open} className={cn('flex-col gap-4 pt-4', open && 'flex')}>
                {children}
            </CardBody>
        </Card>
    );
}

/** What the app may do on GitHub, and where GitHub sends its messages. */
function Shared({
    manifest,
    webhookUrl,
    app,
    github,
}: {
    manifest: string;
    webhookUrl: string;
    app: GitHubShowPageProps['app'];
    github?: GitHubConnection;
}) {
    const asked = useMemo(() => summarise(manifest), [manifest]);
    // The owner of an app can change its rights on GitHub, so for one that is there only GitHub's answer counts.
    const allowed = app
        ? github?.state === 'installed'
            ? Object.entries(github.permissions)
            : []
        : (asked?.permissions ?? []);
    const reads =
        ['contents', 'actions'].every((right) => allowed.some(([name]) => name === right)) &&
        allowed.every(([, level]) => level === 'read');
    return (
        <Fold
            icon="security"
            title="What GitHub shares with Sokmo"
            under={
                reads
                    ? 'It may read code and builds. It cannot change your code.'
                    : 'What the app may do, and where GitHub sends its messages.'
            }
        >
            {allowed.length > 0 && (
                <div className="flex flex-col gap-2.5">
                    <h3 className="lbl">What the app may do</h3>
                    <ul className="flex flex-wrap gap-1.5" aria-label="Permissions">
                        {allowed.map(([name, level]) => (
                            <li
                                key={name}
                                className={cn(
                                    'inline-flex h-[20px] items-center rounded-[3px] border px-1.5 font-mono text-[10.5px]',
                                    level === 'write'
                                        ? 'border-attention-line text-attention-fg'
                                        : 'border-line-strong/70 text-fg-muted',
                                )}
                            >
                                {name}
                                <span className={level === 'write' ? 'font-medium' : 'text-fg'}>:{level}</span>
                            </li>
                        ))}
                    </ul>
                </div>
            )}
            <div className="flex flex-col gap-2.5">
                <h3 className="lbl">Webhook</h3>
                <p className="prose-width text-[12.5px] text-fg-muted">
                    This panel listens here for{' '}
                    {asked && asked.events.length > 0 ? eventWords(asked.events) : 'GitHub messages'}. Sokmo checks the
                    signature of each message and stores the keys encrypted.
                </p>
                <div className="flex items-center gap-2">
                    <span className="flex min-w-0 flex-1 items-center gap-2.5 rounded-md border border-line bg-sunken px-3 py-[7px]">
                        <Webhook size={14} aria-hidden="true" className="shrink-0 text-fg-2" />
                        <code
                            title={webhookUrl}
                            className="min-w-0 truncate font-mono text-[12px] leading-[18px] text-fg"
                        >
                            {webhookUrl}
                        </code>
                    </span>
                    <CopyButton value={webhookUrl} label="Copy" />
                </div>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-5">
                <GuideLink to="connect-github" />
                {app && (
                    <Button href={app.html_url} external newTab variant="default" icon="settings">
                        App settings on GitHub
                    </Button>
                )}
            </div>
        </Fold>
    );
}

function eventWords(events: string[]): ReactNode {
    return events.map((event, index) => (
        <span key={event}>
            {index > 0 && (index === events.length - 1 ? ' and ' : ', ')}
            <code className="font-mono text-[12px] text-fg">{event}</code>
        </span>
    ));
}
