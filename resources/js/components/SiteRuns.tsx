import { Link, useForm } from '@inertiajs/react';
import { useEffect, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { OpenRow, PlainRow } from '@/components/PhoneRows';
import { Picker } from '@/components/Picker';
import { useOpening, type Opened } from '@/hooks/useOpening';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { newFileOnGitHub } from '@/lib/buildFile';
import type { ServerBuild } from '@/lib/findings';
import { panelJson } from '@/lib/panelHttp';
import { siteTabHref } from '@/lib/siteParts';
import { checkPath } from '@/lib/validate';
import type { SiteDetail } from '@/types/models';
import type { PushDestination } from '@/types/pages';

/** The build workflow of a branch, as `GET /sites/{site}/branch?branch=` finds it. */
export interface BranchBuild {
    /** `null` when GitHub did not say. */
    workflow: boolean | null;
    file: string | null;
    /** Whether a push to the branch starts it; `null` when Sokmo cannot tell. */
    builds_branch: boolean | null;
    /** Without a workflow: the one to add, written for the app on that branch. */
    build_file?: string | null;
    /** Whether a server can build the app. Nothing when Sokmo did not read it. */
    server_build?: ServerBuild | null;
}

/** Which branch a site deploys and where Sokmo looks whether it is healthy. */
export function SiteRunsCard({ site, canManage }: { site: SiteDetail; canManage: boolean }) {
    const [open, setOpen] = useState<'branch' | 'health' | null>(null);
    const close = () => setOpen(null);
    const roomy = useRoomy();
    const { data: pushes } = useBranchAnswer<PushDestination['state']>(`/sites/${site.id}/pushes`);
    const help = pushes === 'elsewhere' ? undefined : 'A push to it is built and deployed.';
    const change = (what: 'branch' | 'health', label: string) =>
        canManage && (
            <Button size="sm" variant="default" aria-haspopup="dialog" onClick={() => setOpen(what)}>
                Change<span className="sr-only"> {label}</span>
            </Button>
        );
    return (
        <Card as="section" aria-labelledby="site-runs-title">
            <CardHeader id="site-runs-title" title="What it runs" icon="git-branch" />
            {pushes === 'elsewhere' && (
                <Banner
                    className="mx-4 mb-3"
                    role="status"
                    tone="warning"
                    title="GitHub sends pushes to another address"
                >
                    This panel does not hear about your pushes.{' '}
                    {canManage ? (
                        <Link className="underline" href="/github">
                            Check the GitHub connection.
                        </Link>
                    ) : (
                        'Ask a team owner or admin to check the GitHub connection.'
                    )}
                </Banner>
            )}
            {!roomy && (
                <div className="divide-y divide-line-muted">
                    <PlainRow name="Repository" value={site.repository} mono />
                    {canManage ? (
                        <OpenRow name="Branch" value={site.branch} mono="value" onClick={() => setOpen('branch')} />
                    ) : (
                        <PlainRow name="Branch" value={site.branch} mono />
                    )}
                    {canManage ? (
                        <OpenRow
                            name="Health path"
                            value={site.health_path}
                            mono="value"
                            onClick={() => setOpen('health')}
                        />
                    ) : (
                        <PlainRow name="Health path" value={site.health_path} mono />
                    )}
                    {site.runtime === 'php' && (
                        <OpenRow
                            name="PHP version"
                            value={site.php_version}
                            mono="value"
                            href={siteTabHref(site.id, 'php')}
                        />
                    )}
                    {site.runtime === 'php' && (
                        <OpenRow name="Build" value={buildPlace(site)} href={siteTabHref(site.id, 'build')} />
                    )}
                    {site.server_name && <PlainRow name="Server" value={site.server_name} mono />}
                </div>
            )}
            {roomy && (
                <dl className="divide-y divide-line-muted border-t border-line-muted">
                    <Row label="Repository" value={site.repository} />
                    {/* The menu beside the page names the server on wider screens. */}
                    {site.server_name && <Row label="Server" value={site.server_name} className="lg:hidden" />}
                    <Row label="Branch" value={site.branch} help={help}>
                        {change('branch', 'the branch')}
                    </Row>
                    <Row
                        label="Health path"
                        value={site.health_path}
                        help="Sokmo opens it every minute and after each deploy."
                    >
                        {change('health', 'the health path')}
                    </Row>
                    {site.runtime === 'php' && (
                        <Row label="PHP version" value={site.php_version ?? undefined}>
                            <Button size="sm" variant="default" href={siteTabHref(site.id, 'php')}>
                                Open<span className="sr-only"> PHP</span>
                            </Button>
                        </Row>
                    )}
                    {site.runtime === 'php' && (
                        <Row label="Build" words={buildPlace(site)}>
                            <Button size="sm" variant="default" href={siteTabHref(site.id, 'build')}>
                                Open<span className="sr-only"> Build</span>
                            </Button>
                        </Row>
                    )}
                </dl>
            )}
            <ChangeBranch open={open === 'branch'} site={site} close={close} pushes={pushes} />
            <ChangeHealthPath open={open === 'health'} site={site} close={close} />
        </Card>
    );
}

const buildPlace = (site: SiteDetail) =>
    ({ server: 'On its server', github: 'GitHub Actions', unknown: 'Unknown' })[site.builds_on];

function Row({
    label,
    value,
    words,
    help,
    className,
    children,
}: {
    label: string;
    /** A machine's word, such as a branch. */
    value?: string;
    words?: string;
    help?: string;
    className?: string;
    children?: ReactNode;
}) {
    return (
        <div
            className={cn(
                'grid min-h-11 grid-cols-[7rem_minmax(0,1fr)_auto] items-center gap-x-4 px-4 py-2',
                className,
            )}
        >
            <dt className="text-[12.5px] text-fg-muted">{label}</dt>
            <dd className="flex min-w-0 flex-wrap items-baseline gap-x-3">
                {value && <span className="font-mono text-[12.5px] text-fg [overflow-wrap:anywhere]">{value}</span>}
                {words && <span className="text-[13px] text-fg">{words}</span>}
                {help && <span className="text-[12px] text-fg-muted">{help}</span>}
            </dd>
            {children}
        </div>
    );
}

/** What a page of the panel says about the branches of a repository. */
export function useBranchAnswer<T>(url: string | null) {
    const [answer, setAnswer] = useState<{ url: string; data?: T; failed?: boolean }>();
    useEffect(() => {
        if (!url) return;
        const controller = new AbortController();
        panelJson<T>({ method: 'get', url, signal: controller.signal }).then(
            (data) => !controller.signal.aborted && setAnswer({ url, data }),
            () => !controller.signal.aborted && setAnswer({ url, failed: true }),
        );
        return () => controller.abort();
    }, [url]);
    const current = answer?.url === url ? answer : undefined;
    return { data: current?.data, failed: current?.failed ?? false, loading: Boolean(url) && !current };
}

interface BranchChange {
    site: SiteDetail;
    pushes?: PushDestination['state'];
}

function ChangeBranch({ open, close, ...about }: BranchChange & { open: boolean; close: () => void }) {
    const dialog = useOpening(open && about, close);
    return (
        <Dialog
            open={dialog.open}
            onClose={dialog.opened.close}
            title="Change the branch"
            description="The live release stays until a build of the new branch is deployed."
            locked={dialog.opened.busy}
        >
            {dialog.shown && <BranchForm key={dialog.round} {...dialog.shown} {...dialog.opened} />}
        </Dialog>
    );
}

function BranchForm({ site, pushes, busy, setBusy, close }: BranchChange & Opened) {
    const form = useForm({ branch: site.branch ?? '' });
    const { data, failed } = useBranchAnswer<{ branches: string[] }>(`/sites/${site.id}/branch`);
    const chosen = form.data.branch.trim();
    const changed = chosen !== '' && chosen !== site.branch;
    // A typed name is not looked up letter by letter.
    const listed = data?.branches.includes(chosen) ?? false;
    const build = useBranchAnswer<BranchBuild>(
        changed && listed && site.builds_on === 'github'
            ? `/sites/${site.id}/branch?${new URLSearchParams({ branch: chosen })}`
            : null,
    );
    const branches = data && (listed || !chosen ? data.branches : [chosen, ...data.branches]);

    function submit(event: FormEvent) {
        event.preventDefault();
        form.put(`/sites/${site.id}/branch`, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onSuccess: close,
            onFinish: () => setBusy(false),
        });
    }

    return (
        <form noValidate onSubmit={submit} className="flex flex-col gap-4 text-[12.5px]">
            <Field
                label="Branch"
                error={form.errors.branch}
                hint={failed ? 'The list of branches is not here, so type the name.' : undefined}
            >
                {({ id, describedBy, invalid }) =>
                    failed ? (
                        <TextInput
                            id={id}
                            mono
                            data-autofocus
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            autoCapitalize="none"
                            autoComplete="off"
                            spellCheck={false}
                            value={form.data.branch}
                            onChange={({ target }) => form.setData('branch', target.value)}
                        />
                    ) : (
                        <Picker
                            label="Branch"
                            id={id}
                            autoFocus
                            describedBy={describedBy}
                            invalid={invalid}
                            value={form.data.branch}
                            searchPlaceholder="Find a branch"
                            searchable={(branches?.length ?? 0) > 1}
                            options={(branches ?? [form.data.branch]).map((name) => ({ value: name, label: name }))}
                            onChange={(name) => {
                                form.clearErrors('branch');
                                form.setData('branch', name);
                            }}
                        />
                    )
                }
            </Field>
            <p className="text-fg-muted [overflow-wrap:anywhere] sm:hidden">
                Now: <Name>{site.branch}</Name>.{pushes !== 'elsewhere' && ' A push to it is built and deployed.'}
            </p>
            {changed && (
                <div aria-live="polite" className="flex flex-col gap-3 leading-relaxed text-fg-muted">
                    <p className="[overflow-wrap:anywhere]">
                        A push to <Name>{site.branch}</Name> does not deploy any more.
                    </p>
                    {build.loading ? (
                        <p>Looking for its build workflow…</p>
                    ) : (
                        <BuildOfBranch site={site} branch={chosen} build={build.data} pushes={pushes} />
                    )}
                </div>
            )}
            <ActionBar cancel={close} busy={busy}>
                <Button type="submit" disabled={!changed} loading={busy} loadingText="Saving">
                    Change branch
                </Button>
            </ActionBar>
        </form>
    );
}

/** What the next push to a branch does, and what to change in the repository when it does nothing. */
export function BuildOfBranch({
    site,
    branch,
    build,
    pushes,
}: {
    site: SiteDetail;
    branch: string;
    build?: BranchBuild;
    pushes?: PushDestination['state'];
}) {
    if (site.builds_on === 'unknown') return <p>Where it is built · Unknown. Update Sokmo before the next push.</p>;
    const file = build?.file ?? 'the build workflow';
    if (site.builds_on === 'server' || build?.builds_branch) {
        return <NextPush site={site} branch={branch} file={file} pushes={pushes} />;
    }
    if (build?.workflow && build.builds_branch === false) {
        const line = `branches: [${[...new Set([site.branch, branch])].join(', ')}]`;
        return (
            <Banner tone="warning" title={`A push to ${branch} is not built yet`}>
                <p>
                    Sokmo cannot change your repository. In <Name>.github/workflows/{file}</Name>, on the branch{' '}
                    <Name>{branch}</Name>, put this line under <Name>push:</Name>
                </p>
                <Line value={line} />
            </Banner>
        );
    }
    if (build?.workflow === false) {
        const file = build.build_file ?? '';
        const github = newFileOnGitHub(site.repository ?? '', branch, file);
        return (
            <Banner
                tone="warning"
                title={`${branch} has no build workflow`}
                actions={
                    file && (
                        <>
                            <CopyButton size="sm" value={file} label="Copy the file" />
                            <Button size="sm" variant="default" external newTab href={github.href}>
                                {github.filled ? 'Add it on GitHub' : 'Open GitHub'}
                            </Button>
                        </>
                    )
                }
            >
                Nothing is deployed until the branch has one. Commit it as <Name>.github/workflows/sokmo.yml</Name>.
            </Banner>
        );
    }
    return (
        <p className="[overflow-wrap:anywhere]">
            Sokmo could not see whether a push to <Name>{branch}</Name> is built. Check under <Name>push:</Name> in{' '}
            <Name>{file}</Name> that it is.
        </p>
    );
}

function NextPush({
    site,
    branch,
    file,
    pushes,
}: {
    site: SiteDetail;
    branch: string;
    file: string;
    pushes?: PushDestination['state'];
}) {
    if (pushes === 'elsewhere')
        return <p>GitHub sends pushes to another address. Check the GitHub connection before pushing.</p>;
    return (
        <p className="[overflow-wrap:anywhere]">
            The next push to <Name>{branch}</Name> is built{' '}
            {site.builds_on === 'server' ? (
                <>on {site.server_name ?? 'the server'}</>
            ) : (
                <>
                    by <Name>{file}</Name>
                </>
            )}{' '}
            and deployed.
        </p>
    );
}

function Name({ children }: { children: ReactNode }) {
    return <code className="text-fg [overflow-wrap:anywhere]">{children}</code>;
}

function Line({ value }: { value: string }) {
    return (
        <div className="mt-2 flex flex-wrap items-center gap-3 rounded-md border border-line bg-sunken p-2.5">
            <code className="min-w-0 text-fg [overflow-wrap:anywhere]">{value}</code>
            <CopyButton size="sm" className="ml-auto" value={value} />
        </div>
    );
}

function ChangeHealthPath({ open, site, close }: { open: boolean; site: SiteDetail; close: () => void }) {
    const { shown, round, opened, ...dialog } = useOpening(open && site, close);
    return (
        <Dialog
            open={dialog.open}
            onClose={opened.close}
            title="Change the health path"
            description={
                shown?.release_sha
                    ? 'Sokmo checks it on the live release before it saves it. Nothing restarts.'
                    : 'Sokmo uses it from the first deploy.'
            }
            locked={opened.busy}
        >
            {shown && <HealthPathForm key={round} site={shown} {...opened} />}
        </Dialog>
    );
}

function HealthPathForm({ site, busy, setBusy, close }: { site: SiteDetail } & Opened) {
    const form = useForm({ health_path: site.health_path ?? '/up', anyway: false });
    const errors = form.errors as Record<string, string | undefined>;
    const live = Boolean(site.release_sha);

    function save(anyway: boolean) {
        const health_path = form.data.health_path.trim();
        const problem = checkPath(health_path);
        if (problem) {
            form.setError('health_path', problem);
            return;
        }
        form.transform(() => ({ health_path, anyway }));
        form.put(`/sites/${site.id}/health-path`, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onSuccess: close,
            onFinish: () => setBusy(false),
        });
    }

    return (
        <form
            noValidate
            onSubmit={(event) => {
                event.preventDefault();
                save(false);
            }}
            className="flex flex-col gap-4 text-[12.5px]"
        >
            <p className="text-fg-muted sm:hidden">Sokmo opens it every minute and after each deploy.</p>
            <Field label="Health path" hint="It has to answer with HTTP 200." error={errors.health_path}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        mono
                        data-autofocus
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        autoCapitalize="none"
                        autoComplete="off"
                        spellCheck={false}
                        value={form.data.health_path}
                        onChange={({ target }) => {
                            form.clearErrors();
                            form.setData('health_path', target.value);
                        }}
                    />
                )}
            </Field>
            {errors.unanswered && (
                <Banner tone="warning" title={errors.unanswered} role="alert">
                    Saved like this, the site shows as down until it answers there, and a deploy that does not answer
                    there is taken back. Save it anyway when your next deploy brings this path.
                </Banner>
            )}
            <FormAlert messages={[errors.site]} />
            <ActionBar cancel={close} busy={busy}>
                {errors.unanswered && (
                    <Button variant="default" disabled={busy} onClick={() => save(true)}>
                        Save anyway
                    </Button>
                )}
                <Button
                    type="submit"
                    disabled={form.data.health_path.trim() === site.health_path}
                    loading={busy}
                    loadingText={live ? 'Checking' : 'Saving'}
                >
                    {errors.unanswered ? 'Retry' : live ? 'Check and save' : 'Save'}
                </Button>
            </ActionBar>
        </form>
    );
}
