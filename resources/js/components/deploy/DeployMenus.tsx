import { router } from '@inertiajs/react';
import { useState } from 'react';

import { startBuild } from '@/components/build/startBuild';
import { Button } from '@/components/Button';
import { ExternalLink, Package } from '@/components/icons';
import { Menu, type MenuItem } from '@/components/Menu';
import { shortSha } from '@/lib/format';
import type { DeploymentBuild, DeploymentDetail, SiteDetail } from '@/types/models';

const LABEL = 'More deployment actions';

/** The rare second way to build again. Nothing for a build that used no kept packages. */
function useFreshBuild(deployment: DeploymentDetail, build: DeploymentBuild | null): MenuItem[] {
    const [busy, setBusy] = useState(false);
    if (!build?.can_build_fresh) return [];
    return [
        {
            label: 'Build without kept packages',
            icon: Package,
            detail: 'If a package is missing or acts oddly. Installs all of them again, so it takes longer.',
            disabled: busy,
            onSelect: () => {
                setBusy(true);
                startBuild(deployment.id, { fresh: true }, () => setBusy(false));
            },
        },
    ];
}

/** On the page of a deploy that went live. A phone has all its buttons in here. */
export function LiveDeployMenu({
    deployment,
    site,
    build,
    roomy,
    canDeploy,
    wayBack,
    rollbackSha,
    onRedeploy,
}: {
    deployment: DeploymentDetail;
    site: SiteDetail;
    build: DeploymentBuild | null;
    roomy: boolean;
    canDeploy: boolean;
    /** Where to go back to the release before, when that is possible. */
    wayBack: string | null;
    rollbackSha?: string | null;
    onRedeploy: () => void;
}) {
    const fresh = useFreshBuild(deployment, build);
    const items: MenuItem[] = [];
    if (!roomy) {
        items.push({
            label: 'View site',
            icon: ExternalLink,
            detail: site.domain,
            onSelect: () => void window.open(`https://${site.domain}`, '_blank', 'noopener'),
        });
        if (wayBack) {
            items.push({
                label: 'Roll back',
                icon: 'rollback',
                detail: `Put ${shortSha(rollbackSha ?? '')} live again`,
                onSelect: () => router.visit(wayBack),
            });
        }
    }
    if (canDeploy) {
        items.push({
            label: 'Deploy again',
            icon: 'rocket',
            detail: `Run ${deployment.sha} once more`,
            onSelect: onRedeploy,
        });
    }
    items.push(...fresh, {
        label: `Open ${site.name}`,
        icon: 'site',
        detail: 'Its page in Sokmo',
        onSelect: () => router.visit(`/sites/${site.id}`),
    });
    return <Menu size="md" label={LABEL} items={items} />;
}

/** The ways to start again beside the title of any other deploy that ended. */
export function DeployAgain({
    deployment,
    build,
    broken,
    noRelease,
    onRedeploy,
}: {
    deployment: DeploymentDetail;
    build: DeploymentBuild | null;
    /** It went wrong. The card below says what to do first. */
    broken: boolean;
    /** The build made no release, so only a new build helps, and the card below has it. */
    noRelease: boolean;
    onRedeploy: () => void;
}) {
    const items = useFreshBuild(deployment, build);
    if (broken && !noRelease) {
        items.unshift({
            label: 'Deploy again',
            icon: 'rocket',
            detail: `Retry ${deployment.sha}`,
            onSelect: onRedeploy,
        });
    }
    return (
        <>
            {!broken && !noRelease && (
                <Button icon="rocket" onClick={onRedeploy}>
                    Deploy again
                </Button>
            )}
            {items.length > 0 && <Menu size="md" label={LABEL} items={items} />}
        </>
    );
}
