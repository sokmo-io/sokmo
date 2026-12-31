import { router, useForm, usePage } from '@inertiajs/react';

import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { NewReleaseCard, PanelUpdateCard, ReleaseGoneCard, usePanelUpdate } from '@/components/PanelUpdate';
import { ExternalLink } from '@/components/icons';
import { StatusPill } from '@/components/Badge';
import { Switch } from '@/components/SiteSettingsFields';
import { Time } from '@/components/Time';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { repoDocs } from '@/lib/guides';
import { notify } from '@/lib/toasts';
import type { AboutPageProps, PanelUpdates } from '@/types/pages';

const CHECKS = '/settings/about/checks';

export default function About({ updates, licences }: AboutPageProps) {
    const { panel_version } = usePage().props;
    return (
        <SettingsLayout title="About">
            <FormLayout
                asideAt="2xl"
                aside={
                    <>
                        <Context icon="https" title="Your data" fold="Sokmo collects no statistics">
                            <p>Sokmo collects no statistics and sends no error reports.</p>
                            <ul className="flex flex-col gap-2">
                                <DocsLink href={repoDocs.connections} about="To whom, why, and how to turn it off">
                                    What your panel sends out
                                </DocsLink>
                                <DocsLink href={repoDocs.data} about="Each kind of data, and for how long">
                                    What your panel keeps
                                </DocsLink>
                            </ul>
                        </Context>
                        <Context icon="book" title="Licences" fold="Every library in Sokmo, and who made it">
                            {licences && (
                                <ul>
                                    <DocsLink href="/licences.txt" about="Every library in Sokmo, and who made it">
                                        Licences of all parts
                                    </DocsLink>
                                </ul>
                            )}
                            <p>
                                Rust logo by the Rust project and PHP logo by the PHP Group, via{' '}
                                <a className="underline" href="https://simpleicons.org/">
                                    Simple Icons
                                </a>
                                . Each is shown in one colour, under{' '}
                                <a className="underline" href="https://creativecommons.org/licenses/by-sa/4.0/">
                                    CC BY-SA 4.0
                                </a>
                                .
                            </p>
                            <p>Rust and the Rust logo are trademarks of the Rust Foundation.</p>
                        </Context>
                    </>
                }
            >
                {updates ? (
                    <Updates updates={updates} />
                ) : (
                    <Card>
                        <CardHeader title="Panel" icon="system" description="Running version" />
                        <p className="px-4 pb-4 font-mono text-ui">Sokmo v{panel_version}</p>
                    </Card>
                )}
            </FormLayout>
        </SettingsLayout>
    );
}

function DocsLink({ href, about, children }: { href: string; about: string; children: string }) {
    return (
        <li>
            <a
                className="group flex items-center justify-between gap-3 rounded-md border border-line px-3 py-2 transition-colors duration-[120ms] hover:bg-hover"
                href={href}
                target="_blank"
                rel="noopener noreferrer"
            >
                <span className="min-w-0">
                    <span className="block font-medium text-fg">{children}</span>
                    <span className="block text-fg-muted">{about}</span>
                </span>
                <ExternalLink size={14} aria-hidden="true" className="shrink-0 text-fg-subtle group-hover:text-fg" />
                <span className="sr-only"> (opens in a new tab)</span>
            </a>
        </li>
    );
}

/** The last update has a state that only a newer version knows. */
function UnknownUpdate({ update }: { update: PanelUpdates['last'] }) {
    if (update?.status !== 'unknown') return null;
    return (
        <p className="text-[12.5px] text-fg-muted">
            Update from {update.from_version} to {update.to_version}: Unknown. This version of Sokmo cannot read its
            state.
        </p>
    );
}

function Updates({ updates }: { updates: PanelUpdates }) {
    const { panel_version } = usePage().props;
    const { update, active, away } = usePanelUpdate(updates.last);
    const check = useForm({});
    /** Only a setting of the panel, so the switch moves at once and goes back if it could not be saved. */
    function checkDaily(check_daily: boolean) {
        const undone = () => void notify('error', 'Couldn’t save this. The switch is back where it was.');
        router
            .optimistic<AboutPageProps>(({ updates }) => ({ updates: updates && { ...updates, check_daily } }))
            .put(
                CHECKS,
                { check_daily },
                {
                    preserveScroll: true,
                    showProgress: false,
                    onError: undone,
                    onNetworkError: undone,
                    onHttpException: undone,
                },
            );
    }
    const { release, security } = updates;
    // An older failure says nothing once a newer version is out or runs.
    const failed = update?.status === 'failed' && update.to_version === release?.version;
    return (
        <>
            {update && active && <PanelUpdateCard update={update} away={away} />}
            {security?.gone && !active && <ReleaseGoneCard security={security} looks={updates.check_daily} />}
            {release && !active && (
                <NewReleaseCard key={release.version} updates={{ ...updates, release }} failed={failed} />
            )}
            {update && failed && <PanelUpdateCard update={update} away={false} />}
            <Card>
                <CardHeader
                    title="Panel"
                    icon="system"
                    actions={
                        <Button
                            size="sm"
                            variant="default"
                            onClick={() => check.post(CHECKS, { preserveScroll: true })}
                            loading={check.processing}
                            loadingText="Checking"
                            disabled={active}
                        >
                            Check now
                        </Button>
                    }
                />
                <CardBody className="flex flex-col gap-4">
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                        <span className="font-mono text-ui">Sokmo v{panel_version}</span>
                        {active ? (
                            <StatusPill tone="info">Updating</StatusPill>
                        ) : release ? (
                            <StatusPill tone={security && !security.gone ? 'bad' : 'info'}>
                                {release.version} is ready
                            </StatusPill>
                        ) : (
                            updates.checked_at &&
                            !updates.check_error &&
                            !security && <StatusPill tone="ok">Up to date</StatusPill>
                        )}
                        <span className="text-[12px] text-fg-muted sm:ml-auto">
                            {updates.checked_at ? (
                                <>
                                    Checked <Time at={updates.checked_at} />
                                </>
                            ) : (
                                'Not checked yet'
                            )}
                        </span>
                    </div>
                    {update?.status === 'succeeded' && update.finished_at && (
                        <p className="text-[12.5px] text-fg-muted">
                            Updated from {update.from_version} to {update.to_version} <Time at={update.finished_at} />.
                        </p>
                    )}
                    <UnknownUpdate update={update} />
                    <FormAlert messages={[updates.check_error]} />
                    <Switch
                        label="Look for a new version every three hours"
                        description="Sokmo asks GitHub for its newest release. Nothing about your servers or sites is sent, and nothing installs by itself. When this is off, you don’t hear about security releases."
                        checked={updates.check_daily}
                        onChange={checkDaily}
                    />
                </CardBody>
            </Card>
        </>
    );
}
