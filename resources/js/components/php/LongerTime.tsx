import { router } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { useNow } from '@/hooks/useNow';
import { useOpening, type Opened } from '@/hooks/useOpening';
import { formatList, formatNear } from '@/lib/format';
import { longerTimes } from '@/lib/phpExtensions';
import type { PhpExtensions, SiteDetail } from '@/types/models';

import { HowLong } from './ChangeExtensions';

interface Running {
    site: SiteDetail;
    all: PhpExtensions;
    until: string;
}

const temporary = (all?: PhpExtensions) =>
    (all?.list ?? []).filter((one) => one.kind === 'temporary' && one.on).map((one) => one.name);

/** Moves the end of Xdebug and PCOV. They have one time together. */
export function LongerTime({ running, close }: { /** Null closes it. */ running: Running | null; close: () => void }) {
    const { open, shown, round, opened } = useOpening(running, close);
    const names = temporary(shown?.all);
    return (
        <Dialog
            open={open}
            onClose={opened.close}
            locked={opened.busy}
            size="md"
            title={`Keep ${formatList(names)} on for longer?`}
            description={
                shown &&
                `Now ${names.length > 1 ? 'they turn' : 'it turns'} off ${formatNear(shown.until)}. The new time starts now, and nothing restarts.`
            }
        >
            {shown && <LongerForm key={round} {...shown} {...opened} />}
        </Dialog>
    );
}

function LongerForm({ site, all, until, busy, setBusy, close }: Running & Opened) {
    const now = useNow(30_000);
    const times = longerTimes(until, now);
    const [chosen, setChosen] = useState(String(times[0]?.minutes));
    // A time that is too short by now is gone from the list.
    const minutes = times.some((time) => String(time.minutes) === chosen) ? chosen : String(times[0]?.minutes);
    const [errors, setErrors] = useState<Record<string, string>>({});

    function send() {
        router.put(
            `/sites/${site.id}/php-extensions`,
            { minutes: Number(minutes) },
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(true);
                    setErrors({});
                },
                onSuccess: close,
                onError: setErrors,
                onFinish: () => setBusy(false),
            },
        );
    }

    return (
        <div className="flex flex-col gap-4 text-[12.5px]">
            {times.length > 0 && (
                <HowLong
                    times={times}
                    many={temporary(all).length > 1}
                    minutes={minutes}
                    ends={new Date(now + Number(minutes) * 60_000).toISOString()}
                    onChange={setChosen}
                />
            )}
            <FormAlert messages={Object.values(errors)} />
            <ActionBar cancel={close} busy={busy}>
                <Button
                    onClick={send}
                    disabled={times.length === 0}
                    data-autofocus=""
                    loading={busy}
                    loadingText="Saving"
                >
                    Keep on
                </Button>
            </ActionBar>
        </div>
    );
}
