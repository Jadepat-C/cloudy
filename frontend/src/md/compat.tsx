// The editor is Kanb's. These stand in for the parts of Kanb it leans on: its wording, dialogs and buttons.
import { useEffect, useRef, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { confirmAsk, Dialog as Sheet } from '../ui'

const words: Record<string, string> = {
  'common.cancel': 'Cancel',
  'common.save': 'Save',
  'card.uploading': 'Uploading {{name}}…',
  'errors.forbidden': 'You can’t add files here.',
  'editor.heading': 'Heading', 'editor.bold': 'Bold', 'editor.italic': 'Italic', 'editor.strike': 'Strikethrough', 'editor.code': 'Inline code', 'editor.link': 'Link',
  'editor.copyCode': 'Copy code', 'editor.copied': 'Copied', 'editor.foldAll': 'Fold all headings and bullets', 'editor.unfoldAll': 'Unfold all',
  'editor.bullets': 'Bulleted list', 'editor.numbers': 'Numbered list', 'editor.tasks': 'Checklist', 'editor.quote': 'Quote', 'editor.codeBlock': 'Code block', 'editor.rule': 'Divider',
  'editor.table': 'Table', 'editor.column': 'Column', 'editor.tableTitle': 'Edit table', 'editor.tableNew': 'Insert table', 'editor.tableHeader': 'Header', 'editor.addRow': 'Add row',
  'editor.addColumn': 'Add column', 'editor.addRowBelow': 'Insert a row below', 'editor.addColumnAfter': 'Insert a column to the right', 'editor.deleteRow': 'Delete this row',
  'editor.deleteColumn': 'Delete this column', 'editor.editMarkdown': 'Edit as Markdown', 'editor.tableHint': 'Enter: cell below · Shift+Enter: line break in a cell · Tab: next cell',
  'editor.insertAtCursor': 'Insert at the cursor instead', 'editor.tableChanged': 'The text changed while you were editing, so the table was not saved here.',
  'editor.discardTitle': 'Discard changes?', 'editor.discardTable': 'You changed this table. Close without saving?', 'editor.discard': 'Discard',
  'editor.align.label': 'Alignment', 'editor.align.none': 'default', 'editor.align.left': 'left', 'editor.align.center': 'centre', 'editor.align.right': 'right',
  'editor.textColor': 'Text colour', 'editor.highlight': 'Highlight', 'editor.noColor': 'No colour', 'editor.noHighlight': 'No highlight',
  'editor.colors.red': 'Red', 'editor.colors.orange': 'Orange', 'editor.colors.green': 'Green', 'editor.colors.blue': 'Blue', 'editor.colors.purple': 'Purple',
  'editor.colors.gray': 'Gray', 'editor.colors.yellow': 'Yellow', 'editor.colors.pink': 'Pink',
}
export const t = (key: string, values: Record<string, unknown> = {}) => (words[key] ?? key).replace(/\{\{(\w+)\}\}/g, (_, k: string) => String(values[k] ?? ''))
export const useTranslation = () => ({ t })
export default { t }

export function Dialog({ title, onOpenChange, children, wide }: { open?: boolean; title: string; onOpenChange: (open: boolean) => void; children: ReactNode; wide?: boolean }) {
  return (
    <Sheet title={title} wide={wide} guard onClose={() => onOpenChange(false)}>
      {children}
    </Sheet>
  )
}

export function Button({ variant, size: _size, className = '', ...props }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: 'primary' | 'ghost'; size?: 'sm' }) {
  return <button type="button" className={`${variant === 'primary' ? 'btn-primary' : 'btn'} ${className}`} {...props} />
}

export function ConfirmDialog(props: { title: string; message: string; confirmLabel: string; onConfirm: () => void; onClose: () => void }) {
  const latest = useRef(props)
  latest.current = props
  const asked = useRef(false)
  useEffect(() => {
    if (asked.current) return
    asked.current = true
    const { title, message, confirmLabel } = latest.current
    void confirmAsk(title, { body: message, action: confirmLabel, danger: true }).then((yes) => (yes ? latest.current.onConfirm() : latest.current.onClose()))
  }, [])
  return null
}
