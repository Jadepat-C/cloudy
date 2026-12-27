import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // the content security policy refuses data: fonts, so no asset is folded into the stylesheet
  build: { assetsInlineLimit: (file) => (file.endsWith('.woff2') || file.endsWith('.woff') ? false : undefined) },
  server: { port: 5180, proxy: { '/api': 'http://127.0.0.1:8090' } },
})
