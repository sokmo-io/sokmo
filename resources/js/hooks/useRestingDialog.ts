import { useEffect, useState, useSyncExternalStore } from 'react';

import { subscribeDialogs, topDialog } from '@/lib/dialogStack';

/** The open dialog once it stands still. What is put in it sooner moves along, and its place cannot be measured. */
export function useRestingDialog(): HTMLElement | null {
    const dialog = useSyncExternalStore(subscribeDialogs, topDialog, () => null);
    const [resting, setResting] = useState<HTMLElement | null>(null);

    useEffect(() => {
        let over = false;
        function look() {
            if (over) return;
            const moving = (dialog?.getAnimations?.() ?? []).filter(({ playState }) => playState === 'running');
            if (!moving.length) return setResting(dialog);
            // A finger can take a sheet that still opens, which starts another motion.
            void Promise.allSettled(moving.map(({ finished }) => finished)).then(look);
        }
        look();
        return () => {
            over = true;
        };
    }, [dialog]);

    return resting === dialog ? dialog : null;
}
