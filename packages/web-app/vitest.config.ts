import vue from '@vitejs/plugin-vue'
import Icons from 'unplugin-icons/vite'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [vue(), Icons({ compiler: 'vue3', scale: 1 })],
  test: {
    // The client is browser code: it reaches for WebSocket, fetch and
    // localStorage, none of which exist in a bare node environment.
    environment: 'happy-dom',
    coverage: {
      provider: 'v8',
      // lcov for Codecov, text so a local run says something without a browser.
      reporter: ['text', 'lcov'],
      // The tests themselves and the stand-ins they import are excluded:
      // counting the harness as covered says nothing about the product.
      // `all` so a module no test touches is reported as uncovered instead of
      // being left out of the total, which is how a gap hides.
      all: true,
      include: ['src/**/*.ts'],
      exclude: ['src/**/*.test.ts', 'src/api/fake-socket.ts', 'src/api/fake-client.ts', 'src/**/*.fixtures.ts', 'src/**/*.d.ts'],
    },
  },
})
