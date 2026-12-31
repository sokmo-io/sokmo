import type { ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Banner } from '@/components/FormAlert';
import type { PanelAddress } from '@/types/pages';

const restart = 'sudo systemctl restart sokmo-web sokmo-worker sokmo-maintenance sokmo-background';

/** Why a server can't be added yet, and how to change that. */
export function MissingAddress({ address }: { address: PanelAddress }) {
    const here = typeof window !== 'undefined' && window.location.protocol === 'https:' ? window.location.origin : null;
    const setting = `APP_URL=${here ?? 'https://panel.example.com'}`;
    return (
        <Banner folded tone="warning" title="Give this panel an HTTPS address first">
            <p>
                A new server calls this panel back, and only over https://. The address is now{' '}
                <code className="font-mono">{address.current || 'empty'}</code>.
            </p>
            <ol className="mt-3 grid gap-3">
                <Step number={1}>
                    {here
                        ? 'Keep the address you use now: it has HTTPS.'
                        : address.local || address.docker
                          ? 'Get an https:// address for this computer, for example with a tunnel.'
                          : 'Point a domain to the machine that runs Sokmo, and open the panel there with https://.'}
                </Step>
                {address.docker ? (
                    <Container setting={setting} />
                ) : (
                    <File address={address} setting={setting} here={here} />
                )}
            </ol>
        </Banner>
    );
}

function File({ address, setting, here }: { address: PanelAddress; setting: string; here: string | null }) {
    return (
        <>
            <Step number={2}>
                In <code className="font-mono [overflow-wrap:anywhere]">{address.file}</code>
                {address.local ? ' in the Sokmo folder' : ' on that machine'}, change this line
                {here ? '' : ' to your address, without anything after the domain'}:
                <Line text={setting} />
            </Step>
            <Step number={3}>
                {address.local ? (
                    'Stop Sokmo and start it again.'
                ) : (
                    <>
                        Restart Sokmo there:
                        <Line text={restart} />
                    </>
                )}{' '}
                Then reload this page.
            </Step>
        </>
    );
}

/** A container takes a new setting only when it is made again. What it saved is in the volume. */
function Container({ setting }: { setting: string }) {
    return (
        <>
            <Step number={2}>
                Remove the container. Your data stays in its volume:
                <Line text="docker rm -f sokmo" />
            </Step>
            <Step number={3}>
                Start it again as you did before, now with your address. With the names of the guide, that is:
                <Line
                    text={`docker run -d --name sokmo --restart unless-stopped -p 127.0.0.1:8000:8000 -v sokmo-data:/data -e ${setting} ghcr.io/sokmo-io/sokmo:next`}
                />
            </Step>
        </>
    );
}

function Step({ number, children }: { number: number; children: ReactNode }) {
    return (
        <li className="flex gap-2.5">
            <span
                aria-hidden="true"
                className="grid size-5 shrink-0 place-items-center rounded-full font-mono text-[10.5px] text-fg-2 ring-1 ring-attention-line ring-inset"
            >
                {number}
            </span>
            <div className="min-w-0 flex-1 pt-px">{children}</div>
        </li>
    );
}

function Line({ text }: { text: string }) {
    return (
        <span className="my-1.5 flex items-center gap-2 rounded-md border border-line bg-panel py-1 pr-1 pl-2.5">
            <code className="min-w-0 flex-1 font-mono text-[12px] [overflow-wrap:anywhere]">{text}</code>
            <CopyButton value={text} />
        </span>
    );
}
