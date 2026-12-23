import { router } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { useNow } from '@/hooks/useNow';
import { formatList, formatNear } from '@/lib/format';
import { longerTimes } from '@/lib/phpExtensions';
import type { PhpExtensions, SiteDetail } from '@/types/models';

import { HowLong } from './ChangeExtensions';

/** Moves the end of Xdebug and PCOV. They have one time together. */
export function LongerTime({
    site,
    all,
    until,
    close,
}: {
    site: SiteDetail;
    all: PhpExtensions;
    until: string;
    close: () => void;
}) {
    const now = useNow(30_000);
    const times = longerTimes(until, now);
    const [chosen, setChosen] = useState(String(times[0]?.minutes));
    // A time that is too short by now is gone from the list.
    const minutes = times.some((time) => String(time.minutes) === chosen) ? chosen : String(times[0]?.minutes);
    const [sending, setSending] = useState(false);
    const [errors, setErrors] = useState<Record<string, string>>({});
    const names = all.list.filter((one) => one.kind === 'temporary' && one.on).map((one) => one.name);

    function send() {
        router.put(
            `/sites/${site.id}/php-extensions`,
            { minutes: Number(minutes) },
            {
                preserveScroll: true,
                onStart: () => {
                    setSending(true);
                    setErrors({});
                },
                onSuccess: close,
                onError: setErrors,
                onFinish: () => setSending(false),
            },
        );
    }

    return (
        <Dialog
            open
            onClose={close}
            locked={sending}
            className="w-[min(480px,calc(100vw-2rem))]"
            title={`Keep ${formatList(names)} on for longer?`}
            description={`Now ${names.length > 1 ? 'they turn' : 'it turns'} off ${formatNear(until)}. The new time starts now, and nothing restarts.`}
        >
            <div className="flex flex-col gap-4 text-[12.5px]">
                {times.length > 0 && (
                    <HowLong
                        times={times}
                        many={names.length > 1}
                        minutes={minutes}
                        ends={new Date(now + Number(minutes) * 60_000).toISOString()}
                        onChange={setChosen}
                    />
                )}
                <FormAlert messages={Object.values(errors)} />
                <ActionBar cancel={close} busy={sending}>
                    <Button
                        onClick={send}
                        disabled={times.length === 0}
                        data-autofocus=""
                        loading={sending}
                        loadingText="Saving…"
                    >
                        Keep on
                    </Button>
                </ActionBar>
            </div>
        </Dialog>
    );
}
