interface GridMetrics {
  columns: number
  stride: number
  top: number
  height: number
}

interface AlbumWindow {
  first: number
  last: number
  before: number
  after: number
}

export function albumWindow(count: number, { columns, stride, top, height }: GridMetrics): AlbumWindow {
  const rows = Math.ceil(count / columns)
  const visible = Math.ceil(height / stride) + 1
  const start = Math.max(0, Math.min(rows - visible, Math.floor(top / stride)) - 2)
  const end = Math.min(rows, start + visible + 4)
  return {
    first: start * columns,
    last: Math.min(count, end * columns),
    before: start * stride,
    after: (rows - end) * stride,
  }
}
