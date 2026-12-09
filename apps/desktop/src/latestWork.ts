/** One running task and one replaceable, debounced request. */
export class LatestWork {
  #generation = 0;
  #timer: ReturnType<typeof setTimeout> | null = null;
  #pending: (() => Promise<void>) | null = null;
  #running = false;

  invalidate() {
    this.#generation += 1;
    if (this.#timer !== null) clearTimeout(this.#timer);
    this.#timer = null;
    this.#pending = null;
  }

  schedule(task: (current: () => boolean) => Promise<void>, delay: number) {
    this.invalidate();
    const generation = this.#generation;
    const current = () => generation === this.#generation;
    this.#timer = setTimeout(() => {
      this.#timer = null;
      this.#pending = () => task(current);
      void this.#drain();
    }, delay);
  }

  async #drain() {
    if (this.#running) return;
    this.#running = true;
    try {
      while (this.#pending) {
        const next = this.#pending;
        this.#pending = null;
        await next();
      }
    } finally {
      this.#running = false;
    }
  }
}
