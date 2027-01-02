import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';

import {
    clearToasts,
    dismissToast,
    getToasts,
    LEAVE_MS,
    notify,
    notifyFlash,
    notifyPromise,
    pauseToasts,
    resumeToasts,
    toastDuration,
    updateToast,
    visitToast,
    type PauseReason,
} from './toasts';

const messages = () => getToasts().map((toast) => toast.message);
const staying = () =>
    getToasts()
        .filter((toast) => !toast.leaving)
        .map((toast) => toast.message);
const undo = { label: 'Undo', onSelect: () => {} };

beforeEach(() => {
    vi.useFakeTimers();
});

afterEach(() => {
    for (const reason of ['hover', 'focus', 'touch', 'hidden'] as const) resumeToasts(reason);
    clearToasts();
    vi.useRealTimers();
});

describe('reading time', () => {
    it.each([
        ['a short message gets the minimum', 'success', 10, false, 4000],
        ['a longer one gets 1.8 s and 55 ms a character', 'info', 100, false, 7300],
        ['a very long one stops at 10 s', 'success', 400, false, 10_000],
        ['an error gets half as much again', 'error', 100, false, 10_950],
        ['so does a warning', 'warning', 10, false, 6000],
        ['up to 15 s', 'error', 400, false, 15_000],
        ['an action gets at least 6 s', 'success', 10, true, 6000],
        ['and keeps a longer time', 'success', 100, true, 7300],
    ] as const)('%s', (_, kind, length, action, expected) => {
        expect(toastDuration(kind, 'x'.repeat(length), action)).toBe(expected);
    });

    it('has no end while loading', () => {
        expect(toastDuration('loading', 'Saving…')).toBeNull();
        notify('loading', 'Saving…');
        vi.advanceTimersByTime(60_000);
        expect(staying()).toEqual(['Saving…']);
    });

    it('has no end for a message that lasts', () => {
        const id = notify('warning', 'Check this', { lasting: true });
        vi.advanceTimersByTime(60_000);
        expect(staying()).toEqual(['Check this']);
        pauseToasts('hover');
        resumeToasts('hover');
        vi.advanceTimersByTime(60_000);
        expect(staying()).toEqual(['Check this']);
        dismissToast(id);
        expect(staying()).toEqual([]);
    });

    it('fades the toast out when the time is up', () => {
        notify('success', 'Saved');
        vi.advanceTimersByTime(3999);
        expect(staying()).toEqual(['Saved']);
        vi.advanceTimersByTime(1);
        expect(getToasts()[0].leaving).toBe(true);
        vi.advanceTimersByTime(LEAVE_MS);
        expect(getToasts()).toEqual([]);
    });
});

describe('the queue', () => {
    it('shows three and starts the fourth, with its full time, when one has left', () => {
        ['one', 'two', 'three', 'four'].forEach((message) => notify('success', message));
        expect(messages()).toEqual(['one', 'two', 'three']);
        vi.advanceTimersByTime(3000);
        dismissToast(getToasts()[1].id);
        expect(messages()).toEqual(['one', 'two', 'three']);
        vi.advanceTimersByTime(LEAVE_MS);
        expect(messages()).toEqual(['one', 'three', 'four']);
        const [one, three, four] = getToasts();
        expect(four.order).toBeGreaterThan(Math.max(one.order, three.order));
        vi.advanceTimersByTime(3999);
        expect(staying()).toEqual(['four']);
        vi.advanceTimersByTime(1);
        expect(staying()).toEqual([]);
    });
});

describe('pausing', () => {
    it.each<PauseReason>(['hover', 'focus', 'touch', 'hidden'])(
        'stops the clock for %s and keeps what was left',
        (reason) => {
            notify('success', 'Saved');
            vi.advanceTimersByTime(1000);
            pauseToasts(reason);
            vi.advanceTimersByTime(60_000);
            resumeToasts(reason);
            vi.advanceTimersByTime(2999);
            expect(staying()).toEqual(['Saved']);
            vi.advanceTimersByTime(1);
            expect(staying()).toEqual([]);
        },
    );

    it('leaves at least 1 s after a pause', () => {
        notify('success', 'Saved');
        vi.advanceTimersByTime(3900);
        pauseToasts('hover');
        resumeToasts('hover');
        vi.advanceTimersByTime(999);
        expect(staying()).toEqual(['Saved']);
        vi.advanceTimersByTime(1);
        expect(staying()).toEqual([]);
    });

    it('waits until every reason is gone, also for a toast raised meanwhile', () => {
        pauseToasts('hidden');
        notify('success', 'Saved');
        pauseToasts('hover');
        resumeToasts('hidden');
        vi.advanceTimersByTime(60_000);
        expect(staying()).toEqual(['Saved']);
        resumeToasts('hover');
        vi.advanceTimersByTime(4000);
        expect(staying()).toEqual([]);
    });
});

describe('repeats', () => {
    it('counts the same message, brings it to the front and starts its time over', () => {
        const id = notify('success', 'Copied the SHA');
        notify('success', 'Copied the IP');
        vi.advanceTimersByTime(3000);
        expect(notify('success', 'Copied the SHA')).toBe(id);
        notify('success', 'Copied the SHA');
        expect(getToasts().map(({ message, count }) => [message, count])).toEqual([
            ['Copied the SHA', 3],
            ['Copied the IP', 1],
        ]);
        expect(getToasts()[0].order).toBeGreaterThan(getToasts()[1].order);
        vi.advanceTimersByTime(3999);
        expect(staying()).toEqual(['Copied the SHA']);
    });

    it('counts a repeat of a message that still waits in the queue', () => {
        ['one', 'two', 'three', 'four', 'four'].forEach((message) => notify('success', message));
        dismissToast(getToasts()[0].id);
        vi.advanceTimersByTime(LEAVE_MS);
        expect(getToasts().map(({ message, count }) => [message, count])).toEqual([
            ['two', 1],
            ['three', 1],
            ['four', 2],
        ]);
    });

    it('keeps other kinds, and toasts with an action, apart', () => {
        notify('success', 'Reboots off', { action: undo });
        notify('success', 'Reboots off', { action: undo });
        notify('error', 'Reboots off');
        expect(getToasts().map((toast) => toast.count)).toEqual([1, 1, 1]);
    });
});

describe('loading', () => {
    it('stays for 600 ms before the result takes its place', () => {
        const id = notify('loading', 'Saving…');
        vi.advanceTimersByTime(100);
        updateToast(id, 'success', 'Saved', { action: undo });
        vi.advanceTimersByTime(499);
        expect(getToasts()).toMatchObject([{ id, kind: 'loading' }]);
        vi.advanceTimersByTime(1);
        expect(getToasts()).toMatchObject([{ id, kind: 'success', message: 'Saved', action: undo }]);
        vi.advanceTimersByTime(5999);
        expect(staying()).toEqual(['Saved']);
        vi.advanceTimersByTime(1);
        expect(staying()).toEqual([]);
    });

    it('changes at once when it was shown long enough', () => {
        const id = notify('loading', 'Saving…');
        vi.advanceTimersByTime(600);
        updateToast(id, 'error', 'Not saved');
        expect(getToasts()).toMatchObject([{ id, kind: 'error' }]);
    });

    it('follows a promise in one toast', async () => {
        const id = notifyPromise(Promise.resolve(3), {
            loading: 'Checking…',
            success: (count) => `Checked ${count} sites`,
            error: 'Not checked',
        });
        await vi.advanceTimersByTimeAsync(600);
        expect(getToasts()).toMatchObject([{ id, kind: 'success', message: 'Checked 3 sites' }]);
        const failed = notifyPromise(Promise.reject(new Error('offline')), {
            loading: 'Checking…',
            success: '',
            error: (reason) => `Not checked: ${(reason as Error).message}`,
        });
        await vi.advanceTimersByTimeAsync(600);
        expect(getToasts()[1]).toMatchObject({ id: failed, kind: 'error', message: 'Not checked: offline' });
    });

    it('raises the result again when the loading toast was dismissed', () => {
        const id = notify('loading', 'Saving…');
        dismissToast(id);
        vi.advanceTimersByTime(LEAVE_MS);
        updateToast(id, 'error', 'Not saved');
        expect(messages()).toEqual(['Not saved']);
    });

    it('drops results that arrive after the workspace changed', () => {
        const late = notify('loading', 'Saving…');
        const waiting = notify('loading', 'Checking…');
        updateToast(waiting, 'success', 'Checked');
        clearToasts();
        updateToast(late, 'success', 'Saved');
        vi.advanceTimersByTime(1000);
        expect(getToasts()).toEqual([]);
    });
});

describe('server messages', () => {
    it('raises each response’s flash once', () => {
        const flash = { success: 'Site saved.', error: 'GitHub is not connected.', token: 'x' };
        notifyFlash(flash);
        notifyFlash(flash);
        notifyFlash({});
        notifyFlash(undefined);
        expect(getToasts().map(({ kind, message, count }) => [kind, message, count])).toEqual([
            ['success', 'Site saved.', 1],
            ['error', 'GitHub is not connected.', 1],
        ]);
    });

    it('says what somebody should know without calling it an error', () => {
        notifyFlash({ info: 'Nothing was changed: you work in Client now.' });
        expect(getToasts().map(({ kind, message }) => [kind, message])).toEqual([
            ['info', 'Nothing was changed: you work in Client now.'],
        ]);
    });

    it('says that queued work started, not that it is done', () => {
        const visit = visitToast({ loading: 'Restarting…', failed: 'Not restarted' });
        visit.onStart();
        vi.advanceTimersByTime(700);
        notifyFlash({ started: 'Restarting the app. This page shows when it is done.' });
        visit.onFinish();
        expect(getToasts()).toMatchObject([
            { kind: 'started', message: 'Restarting the app. This page shows when it is done.' },
        ]);
    });

    it('puts a visit’s flash, with its Undo, in the visit’s own toast', () => {
        const visit = visitToast({ loading: 'Turning off…', failed: 'Not changed', action: undo });
        visit.onStart();
        vi.advanceTimersByTime(700);
        notifyFlash({ success: 'Turned off.' });
        visit.onFinish();
        expect(getToasts()).toMatchObject([{ kind: 'success', message: 'Turned off.', action: undo }]);
        notifyFlash({ success: 'Another page’s message.' });
        expect(getToasts()).toHaveLength(2);
        expect(getToasts()[1].action).toBeUndefined();
    });

    it('turns the pressed toast into loading, then into the error', () => {
        const id = notify('success', 'Turned off.', { action: undo });
        const visit = visitToast({ id, loading: 'Turning on…', failed: 'Not changed' });
        visit.onStart();
        expect(getToasts()).toMatchObject([{ id, kind: 'loading', action: undefined }]);
        visit.onError({ operation: 'The server did not answer.' });
        visit.onFinish();
        vi.advanceTimersByTime(600);
        expect(getToasts()).toMatchObject([
            { id, kind: 'error', message: 'The server did not answer.', leaving: false },
        ]);
    });

    it('drops the loading toast when no answer came', () => {
        const visit = visitToast({ loading: 'Turning off…', failed: 'Not changed' });
        visit.onStart();
        visit.onFinish();
        vi.advanceTimersByTime(LEAVE_MS);
        expect(getToasts()).toEqual([]);
    });
});
