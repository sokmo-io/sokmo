import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { ReadOnlyNote } from '@/components/server/bits';
import type { ServerDetail } from '@/types/models';

import type { ServerSetup } from './useServerSetup';

type Confirmation = NonNullable<NonNullable<ServerDetail['connection']>['confirmation']>;

/** The report came from another address than the server says it has. */
export function ConfirmAddress({ confirmation, setup }: { confirmation: Confirmation; setup: ServerSetup }) {
    const { source, address, nonce } = confirmation;
    if (!nonce) return <ReadOnlyNote>An owner needs to confirm the server address.</ReadOnlyNote>;
    return (
        <Banner tone="warning" title="The addresses don’t match">
            <p className="mb-3 break-words">
                The report came from {source} but the server says it is {address}. Continue?
            </p>
            {setup.messages.map(
                (message) =>
                    message && (
                        <p role="alert" key={message}>
                            {message}
                        </p>
                    ),
            )}
            <ActionBar cancel="/servers" busy={setup.starting}>
                <Button variant="primary" loading={setup.starting} onClick={() => setup.confirmAddress(nonce)}>
                    Continue
                </Button>
            </ActionBar>
        </Banner>
    );
}
