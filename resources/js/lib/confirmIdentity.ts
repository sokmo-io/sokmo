import { HttpCancelledError, HttpResponseError, type HttpClient } from '@inertiajs/core';
import { http } from '@inertiajs/react';

import { confirmReason, type Reason } from './confirmReason';
import { expiredPage, promptReload, responseStatus } from './panelHttp';

/** On a 423, the panel lists here how this person can confirm: "password code passkey". */
const HEADER = 'x-sokmo-confirm';

interface Question {
    id: number;
    methods: string[];
    /** What the person is about to do. */
    reason: Reason;
    /** Other things that wait for the same answer. */
    also: string[];
}

/*
 * One question at a time, for the whole panel. A request the server holds back waits here until
 * the dialog is answered, then goes out again unchanged, so whatever sent it just continues.
 */
let question: Question | null = null;
let answered: Promise<boolean> | null = null;
let resolve: ((confirmed: boolean) => void) | null = null;
let nextId = 1;
let cancelled = 0;
const listeners = new Set<() => void>();

function emit(): void {
    listeners.forEach((listener) => listener());
}

export function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => {
        listeners.delete(listener);
        // Nobody is left to answer, so nothing may keep waiting.
        if (listeners.size === 0 && question) answer(question.id, false);
    };
}

export const currentQuestion = () => question;

/** Goes up with each question that somebody left without confirming. */
export const cancelledQuestions = () => cancelled;

export function answer(id: number, confirmed: boolean): void {
    if (question?.id !== id) return;
    const settle = resolve;
    question = answered = resolve = null;
    if (!confirmed) cancelled++;
    emit();
    settle?.(confirmed);
}

function ask(methods: string[], reason: Reason, signal?: AbortSignal): Promise<boolean> {
    if (!answered) {
        question = { id: nextId++, methods, reason, also: [] };
        answered = new Promise((settle) => {
            resolve = settle;
        });
        emit();
    } else if (question && ![question.reason.text, ...question.also].includes(reason.text)) {
        question = { ...question, also: [...question.also, reason.text] };
        emit();
    }
    const { id } = question!;
    signal?.addEventListener('abort', () => answer(id, false), { once: true });
    return answered;
}

/** Wraps Inertia's HTTP client, so visits, forms and plain requests all ask the same way. */
export function confirmingClient(client: HttpClient): HttpClient {
    return {
        async request(config) {
            for (;;) {
                try {
                    return await client.request(config);
                } catch (error) {
                    const methods = error instanceof HttpResponseError && error.response.headers[HEADER];
                    if (!methods || responseStatus(error) !== 423 || listeners.size === 0) throw error;
                    const confirmed = await ask(
                        methods.split(' '),
                        confirmReason(config.method, config.url, config.data),
                        config.signal,
                    );
                    if (!confirmed || config.signal?.aborted) {
                        throw new HttpCancelledError('Not confirmed', config.url);
                    }
                }
            }
        },
    };
}

export type Proof = { password: string } | { code: string } | { credential: string };

/** Sends the proof. Returns what went wrong, or null once it is accepted. */
export async function confirmWith(proof: Proof): Promise<string | null> {
    try {
        await http.getClient().request({
            method: 'post',
            url: 'credential' in proof ? '/confirm/passkey' : '/confirm',
            headers: { Accept: 'application/json' },
            data: proof,
        });
        return null;
    } catch (error) {
        if (error instanceof HttpResponseError) {
            const { status, headers, data } = error.response;
            if (expiredPage(status, headers)) promptReload();
            if (status === 401) return 'You were signed out. Reload the page to sign in again.';
            if (status === 429) return 'Too many tries. Please try again later.';
            if (status === 422) {
                const { errors } = JSON.parse(data) as { errors?: Record<string, string[] | string> };
                const first = Object.values(errors ?? {})[0];
                if (first) return Array.isArray(first) ? first[0] : first;
            }
        }
        return 'Couldn’t check that. Please try again.';
    }
}
