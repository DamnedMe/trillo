// Recording a voice message. The browser records in its own format; when
// the person is done, the recording is decoded and brought to what Trillo
// sends everywhere: one channel, 16 kHz, 16-bit samples. The engine then
// packs it exactly as the desktop does.

/** The rate of Trillo's voice messages (`trillo_media::voice::RATE`). */
const RATE = 16_000;
/** The longest voice message, in seconds (`MAX_SECONDS` there). */
export const LONGEST_SECONDS = 300;

export class Recorder {
  private readonly chunks: Blob[] = [];
  private readonly startedAt = performance.now();
  private readonly meter: AnalyserNode;
  private readonly samples: Uint8Array<ArrayBuffer>;

  private constructor(
    private readonly stream: MediaStream,
    private readonly recorder: MediaRecorder,
    private readonly audio: AudioContext,
  ) {
    recorder.ondataavailable = (e) => {
      if (e.data.size > 0) this.chunks.push(e.data);
    };
    recorder.start();
    this.meter = audio.createAnalyser();
    this.meter.fftSize = 256;
    this.samples = new Uint8Array(this.meter.fftSize);
    audio.createMediaStreamSource(stream).connect(this.meter);
  }

  /** Asks for the microphone and starts. Rejects if the person says no. */
  static async start(): Promise<Recorder> {
    if (!navigator.mediaDevices || typeof MediaRecorder === 'undefined') {
      throw new Error('Questo browser non registra messaggi vocali.');
    }
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
      });
    } catch {
      throw new Error('Trillo non può usare il microfono: dai il permesso nelle impostazioni del browser.');
    }
    return new Recorder(stream, new MediaRecorder(stream), new AudioContext());
  }

  elapsedMs(): number {
    return performance.now() - this.startedAt;
  }

  /** How loud it is right now, from 0 to 1. */
  level(): number {
    this.meter.getByteTimeDomainData(this.samples);
    let peak = 0;
    for (const sample of this.samples) peak = Math.max(peak, Math.abs(sample - 128));
    return Math.min(peak / 96, 1);
  }

  /** Whether it was stopped, one way or the other. */
  private ended = false;

  private release(): void {
    for (const track of this.stream.getTracks()) track.stop();
    if (this.audio.state !== 'closed') void this.audio.close();
  }

  /** Stops and throws the recording away; nothing, once it has ended. */
  cancel(): void {
    if (this.ended) return;
    this.ended = true;
    this.recorder.ondataavailable = null;
    if (this.recorder.state !== 'inactive') this.recorder.stop();
    this.release();
  }

  /** Stops and gives what was heard: 16-bit samples, one channel, 16 kHz. */
  async stop(): Promise<ArrayBuffer> {
    if (this.ended) throw new Error('La registrazione è già stata chiusa.');
    this.ended = true;
    const stopped = new Promise<void>((resolve) => {
      this.recorder.onstop = () => resolve();
    });
    if (this.recorder.state !== 'inactive') this.recorder.stop();
    await stopped;
    try {
      const recorded = await new Blob(this.chunks, { type: this.recorder.mimeType }).arrayBuffer();
      const heard = await this.audio.decodeAudioData(recorded);
      const length = Math.min(Math.ceil(heard.duration * RATE), LONGEST_SECONDS * RATE);
      if (length <= 0) throw new Error('vuoto');
      // The browser itself brings it to one channel at Trillo's rate.
      const offline = new OfflineAudioContext(1, length, RATE);
      const source = offline.createBufferSource();
      source.buffer = heard;
      source.connect(offline.destination);
      source.start();
      const floats = (await offline.startRendering()).getChannelData(0);
      const pcm = new DataView(new ArrayBuffer(floats.length * 2));
      for (let i = 0; i < floats.length; i++) {
        const sample = Math.max(-1, Math.min(1, floats[i]!));
        pcm.setInt16(i * 2, Math.round(sample * 32767), true);
      }
      return pcm.buffer as ArrayBuffer;
    } catch {
      throw new Error('La registrazione non si è potuta leggere: riprova.');
    } finally {
      this.release();
    }
  }
}
