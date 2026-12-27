import { router } from '@inertiajs/react';
import { useEffect } from 'react';

import { previewDeploy } from '@/components/deploy/DeployDialog';
import { useHotkey } from '@/hooks/useHotkeys';
import type { DeploymentRow, PublicId } from '@/types/models';
import { isRestartTarget, type RestartTarget } from './restart';

interface Shortcuts {
    siteId: PublicId;
    latest?: DeploymentRow;
    mayDeploy: boolean;
    mayRollBack: boolean;
    onRollback: () => void;
    onEnvironment: () => void;
}

export function useSiteShortcuts({
    siteId,
    latest,
    mayDeploy,
    mayRollBack,
    onRollback,
    onEnvironment,
}: Shortcuts): void {
    const group = 'This site';
    useHotkey('d', () => previewDeploy(siteId), { description: 'Deploy now', group, enabled: mayDeploy });
    useHotkey('r', onRollback, { description: 'Roll back', group, enabled: mayRollBack });
    useHotkey('e', onEnvironment, { description: 'Environment', group });
    useHotkey('l', () => latest && router.visit(`/deployments/${latest.id}`), {
        description: 'Latest deploy’s log',
        group,
        enabled: Boolean(latest),
    });
}

/**
 * ⌘K hands over here: `?confirm=rollback`, `?confirm=restart-web`, `-worker` or `-all` open the confirm,
 * `?open=latest` goes on to the last deploy. The parameter is dropped once used.
 */
export function useAskedInAddress(
    latest: DeploymentRow | undefined,
    onRollback: () => void,
    onRestart: (target: RestartTarget) => void,
): void {
    useEffect(() => {
        const url = new URL(window.location.href);
        const confirm = url.searchParams.get('confirm');
        const open = url.searchParams.get('open');
        if (!confirm && !open) return;
        url.searchParams.delete('confirm');
        url.searchParams.delete('open');
        window.history.replaceState(window.history.state, '', `${url.pathname}${url.search}${url.hash}`);
        if (open === 'latest' && latest) {
            router.visit(`/deployments/${latest.id}`, { replace: true });
        } else if (confirm === 'rollback') {
            onRollback();
        } else if (confirm?.startsWith('restart-')) {
            const target = confirm.slice('restart-'.length);
            if (isRestartTarget(target)) onRestart(target);
        }
        // Read once, when the page opens.
    }, []);
}
