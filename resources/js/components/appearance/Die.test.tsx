// @vitest-environment happy-dom
import { createRoot } from 'react-dom/client';
import { act } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Die, rollDie } from '@/components/appearance/Die';

let die: SVGSVGElement;
let calm = false;
/** What moves now, and every roll that was started. */
let rolling: { finish: () => void }[] = [];
let rolls: [Keyframe[], KeyframeAnimationOptions][] = [];

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('matchMedia', () => ({ matches: calm }));
    [calm, rolling, rolls] = [false, [], []];
    delete document.documentElement.dataset.input;
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Die />));
    die = document.querySelector('svg')!;
    die.getAnimations = () => [...rolling] as unknown as Animation[];
    die.animate = ((frames: Keyframe[], how: KeyframeAnimationOptions) => {
        rolls.push([frames, how]);
        const roll = { finish: () => void (rolling = rolling.filter((one) => one !== roll)) };
        rolling.push(roll);
        return roll;
    }) as unknown as typeof die.animate;
});
afterEach(() => {
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it('rolls once, short, and moves nothing else on the page', () => {
    rollDie(die);
    expect(rolls).toHaveLength(1);
    const [frames, how] = rolls[0];
    expect(how).toMatchObject({ duration: 300 });
    expect(how.iterations ?? 1).toBe(1);
    expect(new Set(frames.flatMap((frame) => Object.keys(frame)))).toEqual(new Set(['transform', 'offset']));
    // It lands as it lay.
    expect(frames.at(-1)!.transform).toBe('translateY(0) rotate(0deg)');
});

it('starts again when it is pressed while it rolls', () => {
    rollDie(die);
    const first = rolling[0];
    rollDie(die);
    expect(rolls).toHaveLength(2);
    expect(rolling).toHaveLength(1);
    expect(rolling[0]).not.toBe(first);
});

it('lies still for whoever wants no motion, and for the keyboard', () => {
    calm = true;
    rollDie(die);
    calm = false;
    document.documentElement.dataset.input = 'keyboard';
    rollDie(die);
    expect(rolls).toEqual([]);
});
