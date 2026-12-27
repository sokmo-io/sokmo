import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { FormAlert } from '@/components/FormAlert';
import { ReadOnlyNote } from '@/components/server/bits';
import type { ServerDetail } from '@/types/models';

import type { ServerSetup } from './useServerSetup';

/** Goes on at the step that failed. `mismatch`: the server showed another host key, so a person looks at that first. */
export function RetrySetup({
    server,
    setup,
    canManage,
    mismatch,
}: {
    server: ServerDetail;
    setup: ServerSetup;
    canManage: boolean;
    mismatch: boolean;
}) {
    const pinned = Boolean(server.host_key_fingerprint);
    return (
        <div className="flex flex-col items-start gap-3 border-t border-line px-4 py-3.5">
            {canManage ? (
                <>
                    <FormAlert title="Couldn’t retry" messages={setup.messages} />
                    <ActionBar>
                        <Button
                            icon="rollback"
                            variant={mismatch || !pinned ? 'default' : 'primary'}
                            onClick={() => setup.start()}
                            disabled={!pinned}
                            loading={setup.starting}
                            loadingText="Retrying"
                        >
                            Retry
                        </Button>
                        {mismatch && (
                            <Button href="#host-key" icon="firewall">
                                Check the host key
                            </Button>
                        )}
                    </ActionBar>
                    {!pinned && (
                        <p className="self-end text-[12.5px] text-fg-muted">
                            To retry,{' '}
                            <a href="#host-key" className="tap-compact text-accent-fg hover:underline">
                                verify the host key
                            </a>{' '}
                            first.
                        </p>
                    )}
                </>
            ) : (
                <ReadOnlyNote>Only owners and admins can retry provisioning.</ReadOnlyNote>
            )}
        </div>
    );
}
