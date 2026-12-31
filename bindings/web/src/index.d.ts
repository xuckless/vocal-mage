export const version: string;

export type ErrorCode =
  | 'would_block'
  | 'invalid_argument'
  | 'invalid_state'
  | 'unsupported'
  | 'model_error'
  | 'network_error'
  | 'internal';

export class VocalMageError extends Error {
  constructor(code: ErrorCode, message: string);
  readonly code: ErrorCode;
}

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
  job: 'listen' | 'speak' | 'detectLanguage';
  languages: string[];
  testedLanguages: string[];
  capabilities: { partials: boolean; endOfTurnProbability: boolean; context: boolean };
  voices: Voice[];
  license: string;
  credit: string;
  source: string;
  /** Bytes. */
  downloadSize: number;
}

export interface Word {
  text: string;
  /** Seconds from the start of the session. */
  start: number;
  end: number;
  /** Written without a space before it. */
  join: boolean;
}

export interface Progress {
  type: 'progress';
  done: number;
  total: number;
}

export type Event =
  | { type: 'speechStart'; time: number }
  | { type: 'partial'; words: Word[] }
  | { type: 'commit'; words: Word[] }
  | { type: 'endOfTurn'; time: number; probability: number | null }
  | { type: 'audio'; samples: Float32Array; sampleRate: number }
  | Progress
  | { type: 'done' }
  | { type: 'cancelled' }
  | { type: 'error'; code: ErrorCode; message: string };

export interface Session<Input> extends AsyncIterable<Event> {
  /** Copies the input and returns at once. Throws `would_block`, taking nothing, when too much is waiting. */
  push(input: Input): void;
  finish(): void;
  /** Discards queued input and unread events; the last event is then `cancelled`. */
  cancel(): void;
  close(): void;
  [Symbol.dispose](): void;
}

export interface Model {
  readonly info: ModelInfo;
  listen(options: { language: string; sampleRate: number; context?: string[] }): Session<Float32Array | Int16Array>;
  speak(options: { language: string; voice?: string }): Session<string>;
  detectLanguage(
    pcm: Float32Array | Int16Array,
    options: { sampleRate: number; allowed?: string[] },
  ): Promise<{ language: string; probability: number } | null>;
  /** Sessions already open keep working. */
  close(): void;
  [Symbol.dispose](): void;
}

/** The models that run in a browser. */
export function catalogue(): ModelInfo[];

export function loadModel(
  id: string,
  options?: {
    /** A mirror holding `<id>/<file path>`, unpacked, instead of the upstream downloads. */
    baseUrl?: string;
    onProgress?: (event: Progress) => void;
    signal?: AbortSignal;
  },
): Promise<Model>;
