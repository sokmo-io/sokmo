import type { PointerEvent } from 'react';

import { formatLatency, formatTime } from '@/lib/format';
import { median } from '@/lib/health';
import type { PulseStrip } from '@/types/models';

const SLOTS = 24;
const WIDTH = 96;
const HEIGHT = 18;
const GAP = 2;
const BAR = (WIDTH - GAP * (SLOTS - 1)) / SLOTS;

type Health = 'ok' | 'client' | 'fail';

const tone: Record<Health | 'none', string> = {
    ok: 'var(--color-cell-quiet)',
    client: 'var(--color-cell-warn)',
    fail: 'var(--color-cell-bad)',
    none: 'var(--color-line-strong)',
};

const hundredths = (value: number) => Math.round(value * 100) / 100;

const codeAt = (strip: PulseStrip, index: number) => strip.codes?.[index] ?? 200;

function healthOf(code: number): Health {
    return code === 200 ? 'ok' : code >= 400 && code < 500 ? 'client' : 'fail';
}

/** "200 in 41 ms", or only the code when there was no answer. */
function answer(strip: PulseStrip, index: number): string {
    const ms = strip.ms[index];
    return ms === null ? String(codeAt(strip, index)) : `${codeAt(strip, index)} in ${formatLatency(ms)}`;
}

function checkedAt(strip: PulseStrip, index: number): string {
    const later = strip.gaps
        ? strip.gaps.slice(index).reduce((minutes, gap) => minutes + gap, 0)
        : strip.ms.length - 1 - index;
    return formatTime(new Date((strip.at - later) * 60_000).toISOString());
}

/** A round top for the scale, so bar heights read against a stated ceiling. */
function ceiling(ms: number): number {
    const steps = [50, 100, 200, 300, 500, 1000, 2000, 5000, 10000];
    return steps.find((step) => step >= ms) ?? Math.ceil(ms / 10000) * 10000;
}

function summaryOf(strip: PulseStrip, times: number[]): string {
    const total = strip.ms.length;
    const failed = Object.keys(strip.codes ?? {}).length;
    const typical = median(times);
    return (
        `${total - failed} of ${total} recent health checks passed` +
        (failed > 0 ? `, ${failed} failed` : '') +
        (typical !== null ? `, typical response ${formatLatency(Math.round(typical))}` : '') +
        `, last answer ${answer(strip, total - 1)}.`
    );
}

/**
 * The last health checks of a site in a list, oldest on the left. A passing check is a green bar as
 * high as its response time against a round ceiling, a failed one is full height and red (a 4xx
 * amber), and a check not made yet is a faint stub. A page may show hundreds of strips, so one is a
 * line per colour and not an element per bar.
 */
export function Pulse({ strip }: { strip: PulseStrip }) {
    const { ms } = strip;
    const missing = SLOTS - ms.length;
    const times = ms.filter((time, index): time is number => time !== null && codeAt(strip, index) === 200);
    const top = ceiling(Math.max(...times, 1));
    const lines: Partial<Record<Health | 'none', string>> = {};

    function bar(slot: number, health: Health | 'none', height: number) {
        // The round ends reach half a bar further.
        const [x, y, up] = [slot * (BAR + GAP) + BAR / 2, HEIGHT - BAR / 2, Math.max(height - BAR, 0)].map(hundredths);
        lines[health] = `${lines[health] ?? ''}M${x} ${y}v-${up}`;
    }
    for (let slot = 0; slot < missing; slot++) {
        bar(slot, 'none', GAP);
    }
    ms.forEach((time, index) => {
        const health = healthOf(codeAt(strip, index));
        // A fast check keeps a visible floor.
        const share = health === 'ok' ? Math.max(0.28, Math.min(1, (time ?? top) / top)) : 1;
        bar(missing + index, health, share * HEIGHT);
    });

    // A native tooltip for the bar under the pointer.
    function nameBar(event: PointerEvent<HTMLElement>) {
        const { left, width } = event.currentTarget.getBoundingClientRect();
        const index = Math.floor(((event.clientX - left) / width) * SLOTS) - missing;
        event.currentTarget.title = index in ms ? `${answer(strip, index)}, ${checkedAt(strip, index)}` : '';
    }

    return (
        <span className="relative z-1 block w-24" onPointerMove={nameBar}>
            <svg
                role="img"
                aria-label={summaryOf(strip, times)}
                viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
                width={WIDTH}
                height={HEIGHT}
                className="block"
            >
                {(Object.keys(lines) as Array<Health | 'none'>).map((health) => (
                    <path
                        key={health}
                        d={lines[health]}
                        stroke={tone[health]}
                        strokeWidth={BAR}
                        strokeLinecap="round"
                    />
                ))}
            </svg>
        </span>
    );
}
