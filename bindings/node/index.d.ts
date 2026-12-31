/** Every thrown or rejected library error has one of these as `code`. */
export type ErrorCode =
  | 'would_block'
  | 'invalid_argument'
  | 'invalid_state'
  | 'unsupported'
  | 'model_error'
  | 'network_error'
  | 'internal';

export interface VocalMageError extends Error {
  code: ErrorCode;
}

export interface Word {
  text: string;
  /** Seconds from the start of the session. */
  start: number;
  end: number;
  /** Written without a space before it. */
  join: boolean;
}

export type Event =
  | { type: 'speechStart'; time: number }
  /** Replaces the previous partial. */
  | { type: 'partial'; words: Word[] }
  | { type: 'commit'; words: Word[] }
  | { type: 'endOfTurn'; time: number; probability: number | null }
  | { type: 'audio'; samples: Float32Array; sampleRate: number }
  | { type: 'text'; text: string }
  | { type: 'progress'; bytesDone: number; bytesTotal: number }
  | { type: 'done' }
  | { type: 'cancelled' }
  | { type: 'error'; code: ErrorCode; message: string };

export interface Voice {
  id: string;
  name: string;
  language: string;
  license: string;
  credit: string;
}

export interface ModelInfo {
  id: string;
  name: string;
  job: 'listen' | 'speak' | 'detectLanguage' | 'clean';
  capabilities: { partials: boolean; endOfTurnProbability: boolean; context: boolean };
  languages: string[];
  testedLanguages: string[];
  voices: Voice[];
  license: string;
  credit: string;
  source: string;
  /** Bytes. */
  downloadSize: number;
}

export interface Session extends AsyncIterable<Event> {
  /** Audio for a listening session, text for speaking or cleaning. Throws `would_block` when the queue is full. */
  push(data: Float32Array | Int16Array | string): void;
  finish(): void;
  cancel(): void;
  /** Cancels and releases. A pending or later read ends the iteration. */
  close(): void;
  [Symbol.dispose](): void;
  /** Ends after `done`, `cancelled` or `error`. Leaving the loop early cancels. */
  [Symbol.asyncIterator](): AsyncGenerator<Event, void, undefined>;
}

export interface Model {
  listen(options: { language: string; sampleRate: number; context?: string[] }): Session;
  speak(options: { language: string; voice?: string }): Session;
  clean(options: { language: string }): Session;
  /** `null` when nobody speaks. */
  detectLanguage(
    pcm: Float32Array | Int16Array,
    options: { sampleRate: number; allowed?: string[] },
  ): Promise<{ language: string; probability: number } | null>;
  /** Sessions already open keep working. */
  close(): void;
  [Symbol.dispose](): void;
}

export interface LoadOptions {
  /** The folder holding the model's files. Without it they are downloaded. */
  dir?: string;
  cacheDir?: string;
  onProgress?: (progress: { bytesDone: number; bytesTotal: number }) => void;
  signal?: AbortSignal;
}

export const abiVersion: number;
export function catalogue(): ModelInfo[];
export function loadModel(id: string, options?: LoadOptions): Promise<Model>;
