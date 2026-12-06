<script setup lang="ts">
import { ref } from 'vue'

import IconAsc from '~icons/lucide/arrow-up'
import IconDesc from '~icons/lucide/arrow-down'
import IconSort from '~icons/lucide/arrow-up-down'
import IconCheck from '~icons/lucide/check'

import { useMenu } from '../composables/useMenu'

/**
 * The order a list is read in, and an optional switch for what it lists.
 *
 * Picking the order already showing reverses it rather than doing nothing,
 * which is the one gesture that makes a direction control unnecessary: the
 * arrow beside the checked field says which way it currently runs. The switch
 * lives here rather than in the toolbar so a phone's search box keeps its room.
 */
defineProps<{
  label: string
  fields: string[]
  active: string
  descending: boolean
  name: (field: string) => string
  /** A checkable item under the orders, such as album artists over artists. */
  toggle?: { label: string; hint: string; checked: boolean }
}>()
const emit = defineEmits<{ select: [field: string]; toggle: [] }>()

const open = ref(false)
const trigger = ref<HTMLElement | null>(null)
const menu = ref<HTMLElement | null>(null)
const { onKeydown } = useMenu({ open, trigger, menu })

function choose(field: string) {
  open.value = false
  emit('select', field)
}

</script>

<template>
  <div class="relative shrink-0">
    <button
      ref="trigger"
      class="tap-target rounded-control p-2 transition-colors"
      :class="descending || toggle?.checked ? 'text-accent' : 'text-outline hover:text-ink'"
      :aria-label="`${label}: ${descending ? $t('library.sort.descending', { field: name(active) }) : name(active)}`"
      :title="label"
      :aria-expanded="open"
      aria-haspopup="menu"
      @click.stop="open = !open"
    >
      <IconSort class="size-5" />
    </button>

    <div
      v-if="open"
      ref="menu"
      role="menu"
      :aria-label="label"
      class="pop-in absolute right-0 z-10 mt-1 w-48 origin-top-right overflow-hidden rounded-control border border-surface-2 bg-surface py-1 shadow-lg"
      @keydown="onKeydown"
    >
      <button
        v-for="field in fields"
        :key="field"
        role="menuitemradio"
        :aria-checked="field === active"
        class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60"
        :class="field === active ? 'text-accent' : 'text-ink-soft'"
        @click.stop="choose(field)"
      >
        <span class="min-w-0 flex-1 truncate">{{ name(field) }}</span>
        <component
          :is="descending ? IconDesc : IconAsc"
          v-if="field === active"
          class="size-4 shrink-0"
        />
      </button>
      <template v-if="toggle">
        <hr class="my-1 border-surface-2" />
        <button
          role="menuitemcheckbox"
          :aria-checked="toggle.checked"
          :title="toggle.hint"
          class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm transition-colors hover:bg-surface-2/60"
          :class="toggle.checked ? 'text-accent' : 'text-ink-soft'"
          @click.stop="emit('toggle')"
        >
          <span class="min-w-0 flex-1 truncate">{{ toggle.label }}</span>
          <IconCheck v-if="toggle.checked" class="size-4 shrink-0" />
        </button>
      </template>
    </div>
  </div>
</template>
