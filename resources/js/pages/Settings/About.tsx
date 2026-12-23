import { router, useForm, usePage } from '@inertiajs/react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { NewReleaseCard, PanelUpdateCard, usePanelUpdate } from '@/components/PanelUpdate';
import { InlineCode } from '@/components/server/bits';
import { ExternalLink } from '@/components/icons';
import { StatusChip } from '@/components/SettingsNav';
import { Switch } from '@/components/SiteSettingsFields';
import { Time } from '@/components/Time';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { notify } from '@/lib/toasts';
import type { AboutPageProps, PanelUpdates } from '@/types/pages';

const CHECKS = '/settings/about/checks';
const DOCS = 'https://github.com/sokmo-io/sokmo/blob/main/docs';

export default function About({ updates, panel_ip_missing: noAddress, licences }: AboutPageProps) {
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
                                <DocsLink href={`${DOCS}/connections.md`} about="To whom, why, and how to turn it off">
                                    What your panel sends out
                                </DocsLink>
                                <DocsLink href={`${DOCS}/data.md`} about="Each kind of data, and for how long">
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
                {noAddress && <PanelAddress />}
                {updates ? (
                    <Updates updates={updates} />
                ) : (
                    <Card>
                        <CardHeader title="Panel" icon="system" description="Running version" />
                        <p className="p-4 font-mono text-ui">Sokmo v{panel_version}</p>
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

const lockOut = 'Your servers may lock the panel out';

/** SOKMO_PANEL_IP is not set. One setting for the panel, so it stands here and not on every server. */
function PanelAddress() {
    return (
        <section aria-label={lockOut}>
            <Banner folded tone="warning" title={lockOut}>
                <p className="max-w-[68ch]">
                    Each server bans an address after a few failed SSH logins, and none of them knows the address of
                    this panel. Set <InlineCode>SOKMO_PANEL_IP</InlineCode> in the panel’s <InlineCode>.env</InlineCode>{' '}
                    to its public address (several are fine, with commas between them), then restart the panel.
                </p>
            </Banner>
        </section>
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
    const { release } = updates;
    // An older failure says nothing once a newer version is out or runs.
    const failed = update?.status === 'failed' && update.to_version === release?.version;
    return (
        <>
            {update && active && <PanelUpdateCard update={update} away={away} />}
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
                            loadingText="Checking…"
                            disabled={active}
                        >
                            Check now
                        </Button>
                    }
                />
                <div className="flex flex-col gap-4 px-4 pt-1 pb-4">
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                        <span className="font-mono text-ui">Sokmo v{panel_version}</span>
                        {active ? (
                            <StatusChip tone="info">updating</StatusChip>
                        ) : release ? (
                            <StatusChip tone="info">{release.version} is ready</StatusChip>
                        ) : (
                            updates.checked_at && !updates.check_error && <StatusChip tone="ok">up to date</StatusChip>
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
                    <FormAlert messages={[updates.check_error]} />
                    <Switch
                        label="Look for a new version every day"
                        description="Sokmo asks GitHub for its newest release. Nothing about your servers or sites is sent, and nothing installs by itself."
                        checked={updates.check_daily}
                        onChange={checkDaily}
                    />
                </div>
            </Card>
        </>
    );
}
