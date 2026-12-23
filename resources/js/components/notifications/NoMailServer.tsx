import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';

/** How whoever runs the panel sets up its mail. */
export const MAIL_GUIDE = 'https://github.com/sokmo-io/sokmo/blob/main/docs/mail.md';

/** Says that email does not leave this panel, what that means here, and what works instead. */
export function NoMailServer({ children }: { children: ReactNode }) {
    return (
        <Banner
            folded
            tone="warning"
            title="This panel has no mail server"
            actions={
                <Button size="sm" variant="default" href={MAIL_GUIDE} external newTab>
                    How to set it up
                </Button>
            }
        >
            {children} Slack, Discord, Telegram and webhooks work without one.
        </Banner>
    );
}
