import { afterEach, describe, expect, it, vi } from 'vitest'
import { api } from '@/lib/api'
import { createThreatsInOrder, type CreateThreatInput } from '../api/threats'

const inputs: CreateThreatInput[] = [11, 12, 13].map((threatLibrary) => ({
  threatModel: '7',
  wholeSystem: true,
  threatLibrary,
}))

afterEach(() => vi.restoreAllMocks())

describe('createThreatsInOrder', () => {
  it('sends one request at a time, in the given order', async () => {
    let inFlight = 0
    let mostInFlight = 0
    const post = vi.spyOn(api, 'post').mockImplementation(async () => {
      inFlight += 1
      mostInFlight = Math.max(mostInFlight, inFlight)
      await Promise.resolve()
      inFlight -= 1
      return {}
    })

    expect(await createThreatsInOrder(inputs)).toEqual([])
    expect(post.mock.calls).toEqual(inputs.map((input) => ['/threats/', input]))
    expect(mostInFlight).toBe(1)
  })

  it('carries on after a failure and returns the inputs that failed', async () => {
    const post = vi
      .spyOn(api, 'post')
      .mockResolvedValueOnce({})
      .mockRejectedValueOnce(new Error('network'))
      .mockResolvedValueOnce({})

    expect(await createThreatsInOrder(inputs)).toEqual([inputs[1]])
    expect(post).toHaveBeenCalledTimes(3)
  })
})
