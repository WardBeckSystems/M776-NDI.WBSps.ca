/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The state of the NDI rack in the XTM: a copy of GET /api/ndi, and the POSTs that change it.
 *
 * Why a separate file: the face (index.ts) draws the rack, and this file talks to the Tap. The Tap runs NDI®
 * (this repo's rust/): four transmitters and four receivers of NDI audio, in and out of the MXL pool.
 * NDI® is a registered trademark of Vizrt NDI AB.
 */

import { ShownTimer } from '../../src/modules/visible-loop';
import { tapBase } from '../../src/core/tap-base';

/** The Tap's address. Why: the Tap serves /api/ndi on this machine. */
const DAEMON = tapBase();

/** One transmitter, as GET /api/ndi gives it in `.tx`. Why: the face draws an NDI SEND module from it. */
export interface NdiTx {
  n: number; enable: boolean; name: string; src: string; src_label: string; channels: number; rate: number;
  connections: number; dbfs: number[]; sending: boolean; error: string;
}
/** One receiver, as GET /api/ndi gives it in `.rx`. Why: the face draws an NDI RECEIVE module from it. */
export interface NdiRx {
  n: number; enable: boolean; source: string; flow: string; label: string; channels: number; rate: number;
  connections: number; age_s: number; receiving: boolean; dbfs: number[]; error: string;
  /** The slips since RECEIVE: the buffer went empty or too full, or the writer went back to "now" (NDI#2). */
  slips: number;
  /** The audio in the receiver's buffer, in ms (20 … 140; it changes all the time). */
  buffer_ms: number;
}
/** One NDI source that the finder hears. Why: the SOURCE list shows these. */
export interface NdiSource { name: string; url: string }
/** The whole reply of GET /api/ndi. Why: the face reads all its values from this one object. */
export interface Ndi {
  runtime: { loaded: boolean; version: string; path: string; error: string };
  sources: NdiSource[]; tx: NdiTx[]; rx: NdiRx[]; refused: string | null;
}

/** The number of transmitters, and of receivers. Why: it must agree with SLOTS in rust/src/lib.rs. */
const SLOTS = 4;
/**
 * Gives an empty rack: all off, default names, no levels.
 *
 * Why: the face draws this rack before the first reply, and when the Tap does not answer.
 */
export const fresh = (): Ndi => ({
  runtime: { loaded: false, version: '', path: '', error: '' },
  sources: [],
  tx: Array.from({ length: SLOTS }, (_, k) => ({ n: k + 1, enable: false, name: `WBS NDI ${k + 1}`, src: '', src_label: '', channels: 0, rate: 0, connections: 0, dbfs: [], sending: false, error: '' })),
  rx: Array.from({ length: SLOTS }, (_, k) => ({ n: k + 1, enable: false, source: '', flow: `wbs-ndi-rx${k + 1}`, label: `NDI RX ${k + 1}`, channels: 0, rate: 0, connections: 0, age_s: -1, receiving: false, dbfs: [], error: '', slips: 0, buffer_ms: 0 })),
  refused: null,
});

/**
 * Polls GET /api/ndi each 100 ms while the NDI rack shows, and sends changes with POST /api/ndi.
 *
 * Why: the face must show the state and the levels of the transmitters and receivers. The poll stops when the rack
 * is hidden, so that hidden views do not load the Tap ("lazy off screen").
 */
class NdiState {
  a: Ndi = fresh();
  online = false;
  private listeners = new Set<() => void>();
  private meters = new Set<() => void>();
  private shape = '';
  private timer = new ShownTimer(100, () => void this.poll());
  private busy = false;

  /** Adds a listener for a change other than the levels. Why: the face draws the rack again only then. */
  onChange(cb: () => void): () => void { this.listeners.add(cb); return () => this.listeners.delete(cb); }
  /** Adds a listener that runs after each poll. Why: the meters move with each poll. */
  onLevels(cb: () => void): () => void { this.meters.add(cb); return () => this.meters.delete(cb); }
  /** Calls each change listener. Why: one place tells the face to draw the rack again. */
  private emit(): void { this.listeners.forEach((cb) => cb()); }
  /** Polls only while `el` shows on the screen. Why: hidden views must not load the Tap. */
  watch(el: Element): void { this.timer.watch(el); }

  /**
   * Gets GET /api/ndi once. When the Tap does not answer, the rack goes empty and offline.
   *
   * Why: the timer calls this each 100 ms. `busy` stops a second poll while one is open.
   */
  async poll(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      this.a = await (await fetch(`${DAEMON}/api/ndi`, { cache: 'no-store' })).json();
      this.online = true;
    } catch {
      if (this.online) { this.online = false; this.a = fresh(); this.shape = ''; this.emit(); }
      return;
    } finally { this.busy = false; }
    // The shape is the reply without the levels and the buffer fill. The face draws the rack again only when the
    // shape changes.
    const shape = JSON.stringify(this.a, (k, v) => (k === 'dbfs' || k === 'age_s' || k === 'buffer_ms' ? undefined : v));
    if (shape !== this.shape) { this.shape = shape; this.emit(); }
    this.meters.forEach((cb) => cb());
  }

  /**
   * Sends a change to a transmitter or a receiver with POST /api/ndi. The face shows the change at once.
   *
   * Why: the user sees the key change without a wait. The reply, then a poll, give the Tap's true state.
   */
  set(change: { tx?: Partial<NdiTx> & { n: number }; rx?: Partial<NdiRx> & { n: number } }): void {
    if (!this.online) return;
    if (change.tx) Object.assign(this.a.tx[change.tx.n - 1]!, change.tx);
    if (change.rx) Object.assign(this.a.rx[change.rx.n - 1]!, change.rx);
    this.shape = '';
    this.emit();
    void fetch(`${DAEMON}/api/ndi`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) })
      .then(async (r) => { if (r.ok) { const v = await r.json(); if (v && v.tx) this.a = v; } })
      .catch(() => {})
      .finally(() => { this.shape = ''; void this.poll(); });
  }
}

/** The one NDI state of the XTM. Why: all faces of the rack share one poll. */
export const ndi = new NdiState();
