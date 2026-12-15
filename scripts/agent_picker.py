"""Interaction helpers for the Agent combobox shared by browser suites."""

from playwright.sync_api import expect


def agent_picker(page, label):
    return page.get_by_role("combobox", name=label, exact=True)


def choose_agent(page, label, provider):
    trigger = agent_picker(page, label)
    trigger.click()
    page.locator(f'.provider-choice[data-agent-id="{provider}"]').click()
    expect(trigger).to_have_attribute("aria-expanded", "false")
    expect(trigger).to_have_attribute("data-agent-id", provider)
