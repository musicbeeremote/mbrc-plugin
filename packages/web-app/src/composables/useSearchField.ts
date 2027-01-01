import { shallowRef, useTemplateRef } from 'vue'
import type { Ref } from 'vue'

interface SearchField {
  term: Ref<string>
  focusSearch: () => void
  clearSearch: () => void
}

export function useSearchField(initial = ''): SearchField {
  const term = shallowRef(initial)
  const input = useTemplateRef<HTMLInputElement>('searchInput')

  function focusSearch() {
    input.value?.focus({ preventScroll: true })
  }

  function clearSearch() {
    term.value = ''
    focusSearch()
  }

  return { term, focusSearch, clearSearch }
}
