<script setup lang="ts">
import { computed } from 'vue'
import IconUser from '~icons/lucide/user-round'

import { placeholderHue, placeholderInitials } from '../api/display'

const props = defineProps<{ name: string; large?: boolean }>()

const initials = computed(() => placeholderInitials(props.name))
const hue = computed(() => placeholderHue(props.name.trim().toLowerCase()))
</script>

<template>
  <div
    v-if="initials"
    class="cover-placeholder absolute inset-0 grid place-items-center font-semibold select-none"
    :class="large ? 'text-2xl' : 'text-xs'"
    :style="{ '--placeholder-h': hue }"
    aria-hidden="true"
  >
    {{ initials }}
  </div>
  <IconUser
    v-else
    class="absolute inset-0 m-auto text-outline opacity-40"
    :class="large ? 'size-1/3' : 'size-1/2'"
  />
</template>
