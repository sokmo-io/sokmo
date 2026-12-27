import { useRef } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { restartWords, type RestartTarget, type SiteRestart } from './restart';

/** The restart that ⌘K or the banner asks about. */
export function RestartDialog({ domain, restart }: { domain: string; restart: SiteRestart }) {
    const { asking, ask, running, run } = restart;
    // The words stay while the dialog closes.
    const last = useRef<RestartTarget>('web');
    if (asking) last.current = asking;
    const words = restartWords[last.current];
    return (
        <Dialog
            open={asking !== null}
            locked={running !== null}
            onClose={() => ask(null)}
            title={words.question}
            description={domain}
        >
            <p className="text-ui">
                Sokmo restarts {words.what}, so it reads the shared .env again. {words.effect}
            </p>
            <ActionBar cancel={() => ask(null)} busy={running !== null} focusCancel>
                <Button
                    variant="destructive"
                    icon="restart"
                    loading={running !== null}
                    loadingText="Restarting"
                    onClick={() => run(last.current)}
                >
                    Restart
                </Button>
            </ActionBar>
        </Dialog>
    );
}
