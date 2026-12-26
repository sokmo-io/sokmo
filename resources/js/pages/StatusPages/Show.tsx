import { Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { ConfirmButton, CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { PageHeader } from '@/components/PageHeader';
import { StatusPill } from '@/components/Badge';
import { DomainStatus, DomainSteps } from '@/components/status-page/OwnDomain';
import { StatusIncidents } from '@/components/StatusIncidents';
import { StatusMark } from '@/components/StatusLed';
import { useLivePoll } from '@/hooks/useLivePoll';
import { FormLayout } from '@/layouts/FormLayout';
import { plural } from '@/lib/format';
import { publicLabel, publicTone } from '@/lib/statusPages';
import type { DnsTarget, StatusPageDetail, StatusPageDomain } from '@/types/models';
import type { StatusPagesShowPageProps } from '@/types/pages';

export default function ShowStatusPage({
    page,
    incidents,
    new_sites,
    can_manage,
    can_deploy,
    record,
}: StatusPagesShowPageProps) {
    const [busy, setBusy] = useState<'publish' | 'delete' | null>(null);
    const [error, setError] = useState<string | null>(null);
    useLivePoll(true, 30_000, ['page', 'incidents'], 'pause');

    const visit = (kind: 'publish' | 'delete') => ({
        preserveScroll: true,
        onStart: () => {
            setBusy(kind);
            setError(null);
        },
        onError: (errors: Record<string, string>) =>
            setError(Object.values(errors)[0] ?? 'That didn’t work. Try again.'),
        onFinish: () => setBusy(null),
    });
    const publish = (published: boolean) =>
        router.put(`/status-pages/${page.id}/publication`, { published }, visit('publish'));

    return (
        <>
            <PageHeader
                title={page.name}
                crumbs={[{ label: 'Status pages', href: '/status-pages' }, { label: page.name }]}
                badge={
                    <StatusPill tone={page.published ? 'ok' : 'neutral'}>
                        {page.published ? 'Published' : 'Not published'}
                    </StatusPill>
                }
                description={
                    <span className="flex items-center gap-2">
                        <StatusMark tone={publicTone[page.state]} />
                        {page.headline}
                    </span>
                }
                actions={
                    can_manage && (
                        <>
                            <Button variant="default" href={`/status-pages/${page.id}/edit`}>
                                Edit
                            </Button>
                            {page.published ? (
                                <ConfirmButton
                                    question={`Unpublish ${page.name}?`}
                                    description="The link and the badge stop working for visitors at once. You can publish it again at the same address."
                                    confirmLabel="Unpublish"
                                    busyLabel="Unpublishing"
                                    busy={busy === 'publish'}
                                    onConfirm={() => publish(false)}
                                >
                                    Unpublish
                                </ConfirmButton>
                            ) : (
                                <Button
                                    variant="primary"
                                    onClick={() => publish(true)}
                                    loading={busy === 'publish'}
                                    loadingText="Publishing"
                                    disabled={page.sites.length === 0}
                                >
                                    Publish
                                </Button>
                            )}
                        </>
                    )
                }
            />
            <FormAlert messages={[error]} />
            {new_sites.length > 0 && (
                <Card as="section" aria-label="New sites" className="flex flex-wrap items-center gap-3 px-4 py-3">
                    <p className="min-w-0 flex-[1_1_16rem] text-[12.5px] [overflow-wrap:anywhere] text-fg-2">
                        <span className="font-medium text-fg">
                            {plural(new_sites.length, 'new site')} not on this page:
                        </span>{' '}
                        {new_sites.map((site) => site.domain).join(', ')}
                    </p>
                    <Button size="sm" variant="default" href={`/status-pages/${page.id}/edit`}>
                        Review
                    </Button>
                </Card>
            )}
            <FormLayout
                asideFirst
                aside={
                    <>
                        <LinkCard page={page} />
                        {page.domain && !page.domain.live && (
                            <DomainCard page={page} domain={page.domain} record={record} canManage={can_manage} />
                        )}
                    </>
                }
            >
                <Card as="section" aria-labelledby="sites-title">
                    <CardHeader id="sites-title" icon="site" title="Sites" description="As visitors see them" />
                    {page.sites.length === 0 ? (
                        <p className="px-4 pb-4 text-[12.5px] leading-relaxed text-fg-muted">
                            The sites of this page were deleted. {can_manage && 'Edit the page to add others.'}
                        </p>
                    ) : (
                        <ul className="flex flex-col divide-y divide-line-muted">
                            {page.sites.map((site) => (
                                <li
                                    key={site.id}
                                    className="relative flex min-h-11 flex-wrap items-center justify-between gap-x-4 gap-y-1 px-4 py-2.5 hover:bg-hover"
                                >
                                    <div className="flex min-w-0 flex-col gap-0.5">
                                        <h3 className="text-[12.5px] font-medium [overflow-wrap:anywhere]">
                                            <Link
                                                href={`/sites/${site.id}`}
                                                className="text-fg after:absolute after:inset-0 hover:text-accent-fg"
                                            >
                                                {site.name}
                                            </Link>
                                        </h3>
                                        <p className="font-mono text-[11px] text-fg-muted [overflow-wrap:anywhere]">
                                            {site.domain}
                                            {!site.show_domain && ' (not shown)'}
                                        </p>
                                    </div>
                                    <span className="flex items-center gap-3 text-[12px] text-fg-2 tabular-nums">
                                        {site.uptime_percent !== null && (
                                            <span title="Uptime in 90 days">{site.uptime_percent}%</span>
                                        )}
                                        <span className="flex items-center gap-1.5">
                                            <StatusMark tone={publicTone[site.state]} />
                                            {publicLabel[site.state]}
                                        </span>
                                    </span>
                                </li>
                            ))}
                        </ul>
                    )}
                </Card>

                <StatusIncidents page={page} incidents={incidents} canDeploy={can_deploy} />

                {can_manage && (
                    <div className="flex">
                        <ConfirmButton
                            variant="danger"
                            question={`Delete ${page.name}?`}
                            description="The link and the badge stop working. Your sites, their uptime and their incidents stay."
                            confirmLabel="Delete page"
                            busyLabel="Deleting"
                            busy={busy === 'delete'}
                            onConfirm={() => router.delete(`/status-pages/${page.id}`, visit('delete'))}
                        >
                            Delete this page
                        </ConfirmButton>
                    </div>
                )}
            </FormLayout>
        </>
    );
}

function LinkCard({ page }: { page: StatusPageDetail }) {
    return (
        <Card as="section" aria-labelledby="link-title">
            <CardHeader id="link-title" icon="link" title="Public link" />
            <CardBody className="flex flex-col gap-3">
                <p className="font-mono text-[12px] leading-normal text-fg [overflow-wrap:anywhere]">{page.url}</p>
                {page.domain?.live && (
                    <p className="text-[12.5px] leading-relaxed text-fg-muted">
                        This is the page’s own domain. The address on the panel sends visitors here.
                    </p>
                )}
                {page.published ? (
                    <>
                        <div className="flex flex-wrap gap-2">
                            <CopyButton value={page.url} label="Copy link" />
                            <Button variant="default" href={page.url} external newTab>
                                Open
                            </Button>
                        </div>
                        <div className="flex flex-col gap-2 border-t border-line-muted pt-3">
                            <p className="text-[12.5px] leading-relaxed text-fg-muted">
                                For a README or another site: a badge with the state, and the same data as JSON.
                            </p>
                            <div className="flex flex-wrap items-center gap-2">
                                <CopyButton
                                    size="sm"
                                    value={`[![Status](${page.badge_url})](${page.url})`}
                                    label="Copy badge"
                                />
                                <CopyButton size="sm" value={page.json_url} label="Copy JSON link" />
                            </div>
                        </div>
                    </>
                ) : (
                    <p className="text-[12.5px] leading-relaxed text-fg-muted">
                        Visitors get “not found” here until you publish the page.
                    </p>
                )}
            </CardBody>
        </Card>
    );
}

/** How long an answer to "Check now" is worth waiting for. */
const CHECK_TAKES = 60_000;

/** Until visitors can use the page's own domain: what the panel sees, and how to set it up. */
function DomainCard({
    page,
    domain,
    record,
    canManage,
}: {
    page: StatusPageDetail;
    domain: StatusPageDomain;
    record: DnsTarget | null | undefined;
    canManage: boolean;
}) {
    /** The time of the look before the one that somebody asked for. */
    const [asked, setAsked] = useState<{ before: string | null } | null>(null);
    const [limited, setLimited] = useState(false);
    const checking = asked !== null && asked.before === domain.checked_at;
    useLivePoll(checking || domain.checked_at === null, 3_000, ['page'], 'pause');

    useEffect(() => {
        if (!checking) return;
        const timer = window.setTimeout(() => setAsked(null), CHECK_TAKES);
        return () => window.clearTimeout(timer);
    }, [checking]);

    const check = () =>
        router.post(
            `/status-pages/${page.id}/domain/checks`,
            {},
            {
                preserveScroll: true,
                onSuccess: () => {
                    setLimited(false);
                    setAsked({ before: domain.checked_at });
                },
                onHttpException: ({ status }) => {
                    if (status !== 429) return;
                    setLimited(true);
                    return false;
                },
            },
        );

    return (
        <Card as="section" aria-labelledby="domain-title">
            <CardHeader id="domain-title" icon="domain" title="Own domain" description={domain.name} />
            <CardBody className="flex flex-col gap-4">
                <DomainStatus domain={domain} published={page.published} record={record}>
                    {canManage && (
                        <Button variant="default" size="sm" onClick={check} loading={checking} loadingText="Checking">
                            Check now
                        </Button>
                    )}
                    {limited && !checking && <span role="alert">Too many checks. Wait a minute, then try again.</span>}
                </DomainStatus>
                {canManage && domain.state !== 'ready' && (
                    <div className="border-t border-line-muted pt-4">
                        <DomainSteps domain={domain.name} record={record}>
                            Wait a few minutes. The panel finds the record by itself, sets up HTTPS and then sends
                            visitors to the new address. After a change of an old record it can take a day.
                        </DomainSteps>
                    </div>
                )}
            </CardBody>
        </Card>
    );
}
