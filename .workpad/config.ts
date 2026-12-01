import { defineConfig } from '@bigmistqke/workpad'
import claude from '@bigmistqke/workpad/claude'
import wave from './plugins/wave/index.ts'

export default defineConfig({
  plugins: [claude(), wave()],
  // build output and vendored crates hold thousands of files nothing shows
  files: { exclude: ['target', 'vendor'] },
})
