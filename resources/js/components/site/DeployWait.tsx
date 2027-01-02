import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { CommandBox } from '@/components/CommandBox';
import type { DeploymentDetail } from '@/types/models';

/** The worker finishes what it does before it stops, so the command does not wait for it. */
const RESTART = 'sudo systemctl restart --no-block sokmo-worker';

/** Why a deploy has not begun after a minute, as far as Sokmo knows. */
export function DeployWait({ wait, server }: { wait: NonNullable<DeploymentDetail['wait']>; server: string }) {
    if (wait === 'server') {
        return (
            <Banner
                tone="info"
                icon="clock"
                title="Another deploy on this server has not ended yet."
                actions={
                    <Button size="sm" variant="default" href={`/servers/${server}`}>
                        View server
                    </Button>
                }
            >
                Sokmo runs only a few deploys at a time. This one usually starts by itself when there is room.
            </Banner>
        );
    }
    if (wait === 'queue') {
        return (
            <Banner tone="info" icon="clock" title="This deploy waits for its turn.">
                Sokmo may be busy with other work. It usually starts by itself when that is done, so you can close this
                page.
            </Banner>
        );
    }
    if (wait === 'no_sign') {
        return (
            <Banner
                tone="warn"
                icon="alert"
                title="Sokmo may have stopped starting deploys."
                detail={
                    <div className="pt-2">
                        <CommandBox value={RESTART} label="Copy the command" />
                    </div>
                }
            >
                It sees no sign of the program that starts them. If this message stays for two minutes, somebody who can
                sign in to the server that Sokmo runs on can start that program again:
            </Banner>
        );
    }
    return (
        <Banner tone="warn" icon="alert" title="Sokmo cannot tell why this deploy waits.">
            It may still start by itself. Reload this page in a minute.
        </Banner>
    );
}
