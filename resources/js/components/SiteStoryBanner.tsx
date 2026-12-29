import { withCommits } from '@/components/Commit';
import type { ReactNode } from 'react';

import { Banner } from '@/components/Banner';
import { Button, type ButtonSize, type ButtonVariant } from '@/components/Button';
import { Icon } from '@/components/Icon';
import { cn } from '@/lib/cn';
import type { SiteDetail } from '@/types/models';
import type { GuideName } from '@/lib/guides';
import { siteTabHref } from '@/lib/siteParts';
import type { IconName } from '@/lib/status';
import type { SiteStory, StoryStep } from '@/lib/siteStory';
import { changeHref, changeIcon } from '@/lib/whatChanged';

/** What a step does here, for the steps that are not a link. */
export interface StoryActions {
    onRollback?: () => void;
    onRestart?: (target: 'web' | 'all') => void;
    onAppLog?: () => void;
    onRedeploy?: () => void;
    onLogLine?: (line: number) => void;
}

interface StepLook {
    label: string;
    icon: IconName;
    href?: string;
    onClick?: () => void;
    /** On another site, in a new tab. */
    external?: boolean;
}

function look(step: StoryStep, siteId: string, actions: StoryActions): StepLook {
    switch (step.kind) {
        case 'rollback':
            return {
                label: `Roll back to ${step.sha}`,
                icon: 'rollback',
                ...(actions.onRollback
                    ? { onClick: actions.onRollback }
                    : { href: `/sites/${siteId}?confirm=rollback` }),
            };
        case 'restart-web':
            return { label: 'Restart the web server', icon: 'restart', onClick: () => actions.onRestart?.('web') };
        case 'restart-all':
            return { label: 'Restart the app', icon: 'restart', onClick: () => actions.onRestart?.('all') };
        case 'deploy-log':
            return {
                label: step.running ? 'Follow the deploy' : 'See the deploy log',
                icon: 'logs',
                href: `/deployments/${step.deployment}`,
            };
        case 'app-log':
            return { label: 'Open the app’s logs', icon: 'logs', onClick: actions.onAppLog };
        case 'server':
            return { label: 'View server', icon: 'server', href: `/servers/${step.server}` };
        case 'host-key':
            return { label: 'Check the host key', icon: 'server', href: `/servers/${step.server}#host-key` };
        case 'build':
            return { label: 'Open the build', icon: 'github', href: step.url, external: true };
        case 'environment':
            return {
                label: 'Add to environment',
                icon: 'env',
                href: `/sites/${siteId}/environment?key=${encodeURIComponent(step.key)}`,
            };
        case 'extensions':
            return {
                label: step.label,
                icon: 'php',
                href: `${siteTabHref(siteId, 'php')}?add=${step.ids.join(',')}`,
            };
        case 'redeploy':
            return { label: 'Deploy again', icon: 'rocket', onClick: actions.onRedeploy };
        case 'github':
            return { label: 'Set up GitHub', icon: 'github', href: '/github' };
        case 'change':
            return {
                label: 'Review the change',
                icon: changeIcon[step.change.kind],
                href: changeHref(siteId, step.change) ?? '/audit',
            };
        case 'log-line':
            return {
                label: step.label ?? `See line ${step.line} of the log`,
                icon: 'logs',
                onClick: () => actions.onLogLine?.(step.line),
            };
    }
}

export function StepButton({
    step,
    variant,
    size = 'sm',
    siteId,
    actions,
}: {
    step: StoryStep;
    variant: ButtonVariant;
    size?: ButtonSize;
    siteId: string;
    actions: StoryActions;
}) {
    const { label, icon, href, onClick, external } = look(step, siteId, actions);
    return href ? (
        <Button size={size} variant={variant} icon={icon} href={href} external={external} newTab={external}>
            {label}
        </Button>
    ) : (
        <Button size={size} variant={variant} icon={icon} onClick={onClick}>
            {label}
        </Button>
    );
}

/**
 * The one banner about a site that needs a look: how it is now, why, and the next step as the primary button.
 * `thin` leaves the reasons out, for the tabs that are about something else. Only a site that is fine still says there
 * what did not go live, because its own state is good news.
 */
export function SiteStoryBanner({
    story,
    site,
    hashes,
    said,
    meta,
    children,
    thin = false,
    guide = story.guide,
    ...actions
}: {
    story: SiteStory;
    site: SiteDetail;
    hashes: (string | null | undefined)[];
    /** The app's own last words about it, as it printed them. */
    said?: string | null;
    meta?: ReactNode;
    /** Quiet actions beside the steps. */
    children?: ReactNode;
    thin?: boolean;
    /** Another than the one of the story. */
    guide?: GuideName;
} & StoryActions) {
    const { tone, title, facts, news, step, more } = story;
    const siteId = site.id;
    const linked = (text: string) => withCommits(text, site.repository, site.release_sha, site.running_sha, ...hashes);
    const told = thin ? news?.text : facts.join(' ');
    return (
        <Banner
            tone={tone}
            icon={tone === 'ok' ? 'badge-up' : 'alert'}
            plain={tone === 'ok'}
            role={tone === 'bad' ? 'alert' : 'status'}
            title={linked(title)}
            wide={!thin}
            thin={thin}
            // On a phone it would push the page away, and the overview tells it.
            className={thin && tone === 'ok' ? 'max-sm:hidden' : undefined}
            meta={thin ? undefined : meta}
            guide={thin ? undefined : guide}
            detail={
                <>
                    {news && (
                        <p className="mt-0.5 flex items-start gap-1.5 text-[12.5px] leading-snug text-fg-2">
                            <Icon
                                name={news.tone === 'warn' ? 'badge-rolledback' : 'badge-failed'}
                                size={14}
                                className={cn(
                                    'mt-[1.5px] shrink-0',
                                    news.tone === 'warn' ? 'text-attention-fg' : 'text-danger-fg',
                                )}
                            />
                            <span className="min-w-0 [overflow-wrap:anywhere]">{linked(told ?? '')}</span>
                        </p>
                    )}
                    {!thin && said && (
                        <p className="mt-1 font-mono text-[12.5px] leading-snug text-fg [overflow-wrap:anywhere]">
                            {said}
                        </p>
                    )}
                </>
            }
            actions={
                <>
                    {!thin && children}
                    {!thin &&
                        more.map((entry) => (
                            <StepButton
                                key={entry.kind}
                                step={entry}
                                variant="default"
                                siteId={siteId}
                                actions={actions}
                            />
                        ))}
                    {step && (
                        <StepButton
                            step={step}
                            variant={thin ? 'default' : 'primary'}
                            siteId={siteId}
                            actions={actions}
                        />
                    )}
                </>
            }
        >
            {!news && !thin && facts.length > 0 && <span className="text-fg-2">{linked(facts.join(' '))}</span>}
        </Banner>
    );
}
