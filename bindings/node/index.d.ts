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

export type WarningCode =
  | 'clipped_input'
  | 'dropped_speech'
  | 'skipped_text'
  | 'kept_original'
  | 'download_restarted';

/** Something short of failure that changed the result. */
export interface Warning {
  code: WarningCode;
  message: string;
}

export interface Word {
  text: string;
  /** Seconds from the start of the audio. */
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
  | ({ type: 'warning' } & Warning)
  | { type: 'done' }
  | { type: 'cancelled' };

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

// Every option below is required. A missing, unknown or wrongly typed one is `invalid_argument`.

export interface FetchOptions {
  id: string;
  /** Holds one folder per model. */
  cacheDir: string;
  /** `"http://host:port"`, or `null` to connect directly. The environment is not consulted. */
  proxy: string | null;
  /** Throwing from it cancels the download. */
  onProgress: ((progress: { bytesDone: number; bytesTotal: number }) => void) | null;
}

export interface LoadOptions {
  id: string;
  /** The folder holding the model's files. */
  dir: string;
  /** How many threads its work may use at once; 1 or more. */
  threads: number;
}

export interface ListenOptions {
  language: string;
  /** Of the audio you give. */
  sampleRate: number;
  /** Names and terms to favour; `[]` for none. */
  context: string[];
}

export interface SpeakOptions {
  language: string;
  voice: string;
  seed: number | bigint;
}

export interface CleanOptions {
  language: string;
}

export interface DetectOptions {
  sampleRate: number;
  /** `[]` for any. */
  allowed: string[];
}

export interface Session extends AsyncIterable<Event> {
  /** Audio for a listening session, text for speaking or cleaning. Throws `would_block` when the queue is full. */
  push(data: Float32Array | Int16Array | string): void;
  finish(): void;
  cancel(): void;
  /** Cancels and releases. A pending or later read throws `invalid_state`. */
  close(): void;
  [Symbol.dispose](): void;
  /** Ends after `done` or `cancelled`; a failed session throws. Leaving the loop neither cancels nor closes. */
  [Symbol.asyncIterator](): AsyncGenerator<Event, void, undefined>;
}

export interface Model {
  listen(options: ListenOptions): Session;
  speak(options: SpeakOptions): Session;
  clean(options: CleanOptions): Session;
  transcribe(pcm: Float32Array | Int16Array, options: ListenOptions): Promise<{ words: Word[]; warnings: Warning[] }>;
  synthesize(
    text: string,
    options: SpeakOptions,
  ): Promise<{ samples: Float32Array; sampleRate: number; warnings: Warning[] }>;
  /** `null` when nobody speaks. */
  detectLanguage(
    pcm: Float32Array | Int16Array,
    options: DetectOptions,
  ): Promise<{ language: string; probability: number } | null>;
  /** Sessions already open keep working. */
  close(): void;
  [Symbol.dispose](): void;
}

export const abiVersion: number;
export function catalogue(): ModelInfo[];
/** Downloads what is missing and returns the model's folder. Its warnings go to `process.emitWarning`. */
export function fetchModel(options: FetchOptions): Promise<string>;
/** Reads a folder; never downloads. */
export function loadModel(options: LoadOptions): Promise<Model>;
