import { CardHeader } from '@/components/Card';
import { Summary } from '@/components/server/bits';
import { HostKeyCard } from '@/components/server/HostKey';
import { RemoveServerButton } from '@/components/server/RemoveServer';
import { isAccessBlocked } from '@/lib/serverSetup';
import type { ServerDetail } from '@/types/models';

import { StartAccess } from './StartAccess';
import type { ServerSetup } from './useServerSetup';

function blockedBy(server: ServerDetail) {
    if (!isAccessBlocked(server)) return undefined;
    return server.provision_error?.includes('Sign in once') ? 'no-sign-in' : 'no-key';
}

/** The last question before the setup: whether an owner still gets in when SSH takes no passwords. */
export function ConfirmAccess({ server, setup }: { server: ServerDetail; setup: ServerSetup }) {
    return (
        <>
            <CardHeader title="Confirm access" icon="ssh-key" />
            <div className="grid grow content-start gap-3 px-4 pb-4">
                {server.host_key_fingerprint ? (
                    <StartAccess server={server} setup={setup} blocked={blockedBy(server)} />
                ) : (
                    <HostKeyCard server={server} mismatch={false} />
                )}
            </div>
            {server.status === 'waiting' && (
                <details className="group border-t border-line">
                    <Summary icon="settings">Server options</Summary>
                    <div className="flex justify-end px-4 pt-1.5 pb-4">
                        <RemoveServerButton server={server} disabled={false} />
                    </div>
                </details>
            )}
        </>
    );
}
