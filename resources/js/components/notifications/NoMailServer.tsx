import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { repoDocs } from '@/lib/guides';

/** Says that email does not leave this panel, what that means here, and what works instead. */
export function NoMailServer({ children }: { children: ReactNode }) {
    return (
        <Banner
            folded
            tone="warning"
            title="This panel has no mail server"
            actions={
                <Button size="sm" variant="default" href={repoDocs.mail} external newTab>
                    How to set it up
                </Button>
            }
        >
            {children} Slack, Discord, Telegram and webhooks work without one.
        </Banner>
    );
}
