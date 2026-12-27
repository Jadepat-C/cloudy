// The files pdf.js fetches while reading a PDF (image decoders, character maps, fonts) are served by us.
import { cpSync } from 'node:fs'

for (const dir of ['wasm', 'cmaps', 'standard_fonts']) cpSync(`node_modules/pdfjs-dist/${dir}`, `public/pdfjs/${dir}`, { recursive: true })
