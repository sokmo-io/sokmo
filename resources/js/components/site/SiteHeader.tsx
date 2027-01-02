import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { BuildSummary } from '@/components/build/BuildPanel';
import { Button } from '@/components/Button';
import { Ident } from '@/components/Ident';
import { GitHub, Server } from '@/components/icons';
import { PartMark, RuntimeChip, RuntimeMark } from '@/components/icons/Chips';
import { Menu } from '@/components/Menu';
import { PageHeader } from '@/components/PageHeader';
import { PartPicker } from '@/components/PartPicker';
import { DetailsToggle } from '@/components/PhoneRows';
import { DefaultMark } from '@/components/visitors/DefaultSite';
import { useNow } from '@/hooks/useNow';
import { useSiteSwitcher } from '@/hooks/useSiteSwitcher';
import { useWide } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { timeAgo } from '@/lib/format';
import { ariaKeys, withShortcut } from '@/lib/hotkeys';
import { protectionLook } from '@/lib/protection';
import { siteParts, siteTabHref, siteTabLabel, siteTabVisit } from '@/lib/siteParts';
import type { Readiness } from '@/lib/siteReadiness';
import { lookFor, siteStatus } from '@/lib/status';
import type { HealthCheck, SiteDetail } from '@/types/models';
import type { SiteShowPageProps, SiteTab } from '@/types/pages';
import { LaravelSecurity } from './LaravelSecurity';
import { SiteAddress } from './SiteAddress';

/** The pages about something else than the release. Beside backups, "Roll back" would even read as one of data. */
const ownWork = new Set<SiteTab>(['backups', 'database', 'redis', 'php', 'protection', 'settings', 'build']);
/** On a phone the bar with Deploy would cover these pages, so there it is in their menu. */
const deployInMenu = new Set<SiteTab>(['environment', 'logs', 'queue']);

/** What a deploy and a way back can do now. */
export interface ReleaseActions {
    deploying: boolean;
    mayDeploy: boolean;
    mayRollBack: boolean;
    hasRollback: boolean;
    onDeploy: () => void;
    onRollback: () => void;
}

/** One line of facts on a phone, and the others when somebody asks for them. */
function SiteFacts({ site }: { site: SiteDetail }) {
    const [facts, setFacts] = useState(false);
    return (
        <div className="flex min-w-0 flex-col gap-1 pointer-coarse:gap-2">
            <span
                id="site-facts"
                className={cn(
                    'flex flex-wrap items-center gap-x-5 gap-y-1 nums text-[12px] text-fg-muted lg:flex-nowrap pointer-coarse:[&>span]:min-w-0 pointer-coarse:[&>span]:inline-flex pointer-coarse:[&>span]:min-h-9 pointer-coarse:[&>span]:items-center',
                    !facts && 'max-sm:flex-nowrap max-sm:[&_[data-more]]:hidden',
                )}
            >
                <SiteAddress
                    site={site}
                    className={cn('font-sans text-[12.5px] lg:hidden', !facts && 'max-sm:[&>span]:truncate')}
                />
                <span className="inline-flex shrink-0 items-center gap-1.5">
                    <PartMark part="laravel" size={15} />
                    <span className={cn(!facts && 'max-sm:sr-only')}>
                        Laravel{site.laravel_major && ` ${site.laravel_major}`}
                    </span>
                    <RuntimeChip
                        runtime={site.runtime}
                        runs={site.php_version}
                        builtWith={site.built_with}
                        className={cn('ml-1 text-[11.5px]', !facts && 'max-sm:hidden!')}
                    />
                    {!facts && (
                        <span className="inline-flex sm:hidden">
                            <RuntimeMark runtime={site.runtime} size={17} />
                        </span>
                    )}
                </span>
                {site.repository && (
                    <span
                        data-more=""
                        title={site.repository + (site.branch ? `@${site.branch}` : '')}
                        className="inline-flex min-w-0 items-center gap-1.5"
                    >
                        <GitHub size={14} className="shrink-0 text-fg-subtle" />
                        <span className="min-w-0 font-mono text-[11.5px] [overflow-wrap:anywhere] lg:truncate">
                            {site.repository}
                            {site.branch ? `@${site.branch}` : ''}
                        </span>
                    </span>
                )}
                {site.server_name && (
                    <span data-more="" className="inline-flex max-w-full min-w-0 items-center gap-1.5 max-lg:flex-wrap">
                        <Server size={14} className="shrink-0 text-fg-subtle" aria-hidden="true" />
                        {site.server_id ? (
                            <Link
                                href={`/servers/${site.server_id}`}
                                title={site.server_name}
                                className="tap-compact inline-flex min-w-0 items-center text-fg-2 pointer-coarse:-my-1.5 pointer-coarse:py-1.5 hover:text-accent-fg hover:underline"
                            >
                                <span className="min-w-0 font-mono text-[11.5px] lg:truncate">{site.server_name}</span>
                            </Link>
                        ) : (
                            <span className="font-mono text-[11.5px] text-fg-2">{site.server_name}</span>
                        )}
                        {site.server_ip && (
                            <span data-more="" className="contents">
                                <Ident
                                    kind="ip"
                                    value={site.server_ip}
                                    ssh
                                    className="text-fg-muted lg:shrink-0 lg:max-xl:hidden"
                                />
                            </span>
                        )}
                    </span>
                )}
                {Boolean(site.default_for?.length) && (
                    <span data-more="" className="inline-flex shrink-0 font-sans">
                        <DefaultMark />
                    </span>
                )}
                <DetailsToggle open={facts} controls="site-facts" onToggle={() => setFacts(!facts)} />
            </span>
            <LaravelSecurity site={site} />
        </div>
    );
}

function DeployButtons({
    deploying,
    mayDeploy,
    mayRollBack,
    hasRollback,
    onDeploy,
    onRollback,
    leads,
}: ReleaseActions & {
    /** One primary button a page: the banner's step and the card of a tab come first. */
    leads: boolean;
}) {
    return (
        <>
            <span
                className="grid max-sm:flex-1"
                tabIndex={hasRollback ? undefined : 0}
                title={!hasRollback ? 'No previous healthy release is available.' : undefined}
            >
                <Button
                    variant="default"
                    icon="rollback"
                    disabled={!mayRollBack}
                    aria-keyshortcuts={ariaKeys('r')}
                    title={hasRollback ? withShortcut('Roll back', 'r') : 'No previous healthy release is available.'}
                    onClick={onRollback}
                >
                    Roll back
                </Button>
            </span>
            <Button
                variant={leads ? 'primary' : 'default'}
                icon="rocket"
                title={withShortcut('Deploy now', 'd')}
                aria-keyshortcuts={ariaKeys('d')}
                onClick={onDeploy}
                loading={deploying}
                loadingText="Deploying"
                disabled={!mayDeploy}
                className="max-sm:order-last"
            >
                Deploy now
            </Button>
        </>
    );
}

function stateLabel(site: SiteDetail, last?: HealthCheck): string {
    const { label } = lookFor(siteStatus, site.status);
    if (last && site.status === 'up') return `${label} · ${last.status_code}`;
    if (last && site.status === 'unchecked') return `${label} · last check ${timeAgo(last.checked_at)}`;
    return label;
}

export function SiteHeader({
    tab,
    site,
    php,
    protection,
    build,
    pulse,
    state,
    actions,
    leads,
    dirty,
    canDeploy,
}: Pick<SiteShowPageProps, 'tab' | 'site' | 'php' | 'protection' | 'build' | 'pulse'> & {
    state: Readiness;
    actions: ReleaseActions;
    /** The white button of the page is Deploy. */
    leads: boolean;
    /** A form on the page has changes. */
    dirty: boolean;
    canDeploy: boolean;
}) {
    const wide = useWide();
    const now = useNow(60_000, tab === 'protection');
    const switcher = useSiteSwitcher(site, tab);
    if (tab === 'build') {
        return (
            <PageHeader
                within
                // Not a plain text: on a phone nothing else names the page.
                title={<>Build</>}
                crumbs={[{ label: 'Settings', href: siteTabHref(site.id, 'settings') }, { label: 'Build' }]}
                backLink={{ href: siteTabHref(site.id, 'settings'), label: 'Settings' }}
                description={<BuildSummary site={site} build={build} />}
            />
        );
    }
    return (
        <PageHeader
            crumbs={[
                { label: 'Sites', href: '/sites' },
                {
                    label: site.name,
                    switcher,
                },
            ]}
            title={site.name}
            part={tab === 'php' && php ? `PHP ${php.version}` : siteTabLabel(tab)}
            address={<SiteAddress site={site} className="text-[13px]" />}
            pages={
                <PartPicker
                    name={site.name}
                    tab={tab}
                    parts={siteParts(site)}
                    state={
                        tab === 'protection' && protection
                            ? [protectionLook(protection, now)]
                            : [
                                  {
                                      tone: lookFor(siteStatus, site.status).tone,
                                      label: stateLabel(site, pulse.at(-1)),
                                  },
                                  ...(state.environmentPending
                                      ? [{ tone: 'info' as const, label: 'Environment pending' }]
                                      : []),
                              ]
                    }
                    visit={siteTabVisit}
                />
            }
            menu={
                !wide &&
                canDeploy &&
                !state.beforeFirst &&
                deployInMenu.has(tab) && (
                    <Menu
                        size="md"
                        label={`More actions for ${site.name}`}
                        items={[
                            {
                                label: state.deploying ? 'Deploying' : 'Deploy now',
                                icon: 'rocket',
                                disabled: !actions.mayDeploy || state.deploying,
                                onSelect: () => actions.onDeploy(),
                            },
                            {
                                label: 'Roll back',
                                icon: 'rollback',
                                detail: actions.hasRollback ? undefined : 'No previous healthy release is available.',
                                disabled: !actions.mayRollBack,
                                onSelect: () => actions.onRollback(),
                            },
                        ]}
                    />
                )
            }
            description={tab === 'overview' && <SiteFacts site={site} />}
            // On a phone these stay at the bottom of the screen, except where they stand in the way of something else.
            actionsClassName={
                dirty || ownWork.has(tab) || deployInMenu.has(tab)
                    ? 'max-lg:hidden'
                    : canDeploy && !state.beforeFirst
                      ? 'site-actions'
                      : undefined
            }
            actions={canDeploy && !state.beforeFirst && <DeployButtons {...actions} leads={leads} />}
        />
    );
}
