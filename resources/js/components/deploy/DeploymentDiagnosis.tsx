import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import type { DeploymentRow, SiteDetail } from '@/types/models';

export function DeploymentDiagnosis({
    deployment,
    serverId,
    showLog = false,
}: {
    deployment: DeploymentRow;
    serverId: SiteDetail['server_id'];
    showLog?: boolean;
}) {
    const down = deployment.restored_healthy === false;
    const server = deployment.cause === 'server';
    const restored = deployment.status === 'rolled_back' && deployment.restored_healthy === true;
    const failed = deployment.status === 'failed' && deployment.cause === 'app';
    if (!down && !server && !restored && !failed) {
        return null;
    }

    const title = down
        ? 'Rolled back, but the previous release is failing too: the server may be the problem'
        : server
          ? 'Not rolled back: the server has a problem'
          : restored
            ? 'Rolled back. The previous release is healthy again.'
            : 'The new release failed.';

    return (
        <Banner
            title={title}
            tone={down || failed ? 'bad' : 'warn'}
            role={down ? 'alert' : 'status'}
            icon={restored ? 'rollback' : 'alert'}
            actions={
                <span className="flex flex-col gap-2">
                    {(down || server) && serverId && (
                        <Button size="sm" variant="default" href={`/servers/${serverId}`} icon="server">
                            View server
                        </Button>
                    )}
                    {showLog && (
                        <Button size="sm" variant="default" href={`/deployments/${deployment.id}`} icon="logs">
                            See the deploy log
                        </Button>
                    )}
                </span>
            }
        >
            {deployment.findings?.map(({ message, action }) => (
                <span className="mt-1 block text-fg-2" key={message}>
                    {message}. {action}
                </span>
            ))}
        </Banner>
    );
}
