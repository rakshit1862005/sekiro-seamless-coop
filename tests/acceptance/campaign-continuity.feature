# Manual acceptance spec for the proposed mod. Each scenario starts from its own fixture.
# Run @first_playtest on two PCs. @fault_injection needs a test build that can pause
# a checkpoint or item grant. @late_campaign needs a save at the specified encounter.
# Capture each game's build ID, role, before/after game state and logs for every run.
Feature: Two players can finish and resume the same Sekiro campaign

  Background:
    Given two PCs running the same Sekiro 1.06 and mod builds
    And each player has a disposable co-op character and a recorded vanilla save checksum

  @first_playtest
  Scenario: Both players can affect the same fight
    Given both players are at the same Ashina Outskirts idol
    When the guest grapples into view and engages a guard while the host watches
    And the guard attacks the guest and the guest deflects
    Then the host sees the guest's traversal and the guard attacking the guest
    And both see the posture change on the same guard
    When either player delivers the finishing deathblow
    Then the guard dies once on both screens

  # A door opening in-session and its state surviving map reload are separate observations.
  # https://github.com/Tihvert/sekiro-coop/issues/3
  @first_playtest
  Scenario: An idol and a shortcut survive travel and separate restarts
    Given both players have yet to open the chosen shortcut or activate the chosen idol
    When the guest opens the shortcut and either player activates the idol
    And both travel away, return, then quit and restart separately
    Then each co-op character can travel to that idol and pass through the opened shortcut
    And the original vanilla save on each PC has its recorded checksum

  # A reported wipe counted two deaths 79 seconds apart while the first player was alive.
  # https://github.com/Tihvert/sekiro-coop/pull/6
  @first_playtest
  Scenario: Staggered deaths with a survivor preserve encounter progress
    Given the host has died, reloaded and regained control while the guest stayed alive
    And a wounded miniboss is still in the current encounter
    When the guest dies 79 seconds after the host's death while the host is still alive
    Then the session stays active and the party wipe count does not increase
    And the encounter keeps the miniboss's remaining health bars

  @first_playtest
  Scenario: A real party wipe resets only the current attempt
    Given the party opened a shortcut and then removed one of Gyoubu's health bars
    When both players exhaust resurrection and are dead at the same time
    Then both return to the idol in the same session
    And Gyoubu starts the next attempt with all health bars on both screens
    And the shortcut remains open and neither player received a victory reward

  @first_playtest
  Scenario: A boss victory survives separate reloads and a change of host
    Given each character has a different equipped loadout and has never defeated Gyoubu
    When the guest uses resurrection and the party then defeats Gyoubu for the first time
    And both save, quit and restart their co-op characters separately
    Then both worlds record Gyoubu defeated and each character has one Gyoubu battle memory
    And each character retains its own loadout
    When the former guest hosts and the former host joins
    Then the boss remains defeated and neither character receives a second memory
    And each original vanilla save has its recorded checksum

  # Both codebases can stop waiting for the host's flags after 15 seconds.
  # https://github.com/Tihvert/sekiro-coop/blob/ff0129c2524e91d8aec3aca0ffc3a42b8d9c7415/crates/coop-dll/src/world.rs#L1289-L1317
  @fault_injection
  Scenario: The host checkpoint arrives after the guest has loaded an older map
    Given the host has opened a shortcut that is still closed in the guest's last checkpoint
    When the guest reconnects and delivery of the host checkpoint is delayed for 20 seconds
    Then the guest cannot commit changes to the shared campaign during catch-up
    When checkpoint delivery resumes
    Then both agree that the shortcut is open and both can use it
    And the delayed guest did not revert the host's shortcut

  # The fork keeps accepted item grants in memory and clears them on disconnect.
  # https://github.com/xClouDuk/CooP-Sekiro/blob/c04de372d631e3d0971c2a686cf082d8c8643e6a/crates/coop-dll/src/itemdrop.rs#L827-L835
  @fault_injection
  Scenario Outline: An interrupted trade conserves item quantity
    Given the host has three Pellets and the guest has one, counting inventory and storage
    When the host drops one Pellet and the guest claims it
    And the guest process is stopped <boundary>
    And the guest restarts, rejoins and finishes recovery twice
    Then the host owns two Pellets and the guest owns two Pellets
    And the claimed drop is absent from the map for both players

    Examples:
      | boundary                                                    |
      | after the host accepts the claim and before the guest grant |
      | after the guest save contains the grant and before its ack  |

  @late_campaign
  Scenario: The Owl decision survives a guest reconnect during the cutscene
    Given both players have reached Owl's Iron Code decision in the same campaign
    When the host chooses to break the Iron Code and the guest reconnects during the transition
    Then both saves have the chosen story branch when reopened independently
    And both characters can advance the next encounter on that branch

  # A player reported a missing post-Dragon warp and an inaccessible destination idol.
  # https://github.com/Tihvert/sekiro-coop/issues/2
  @late_campaign
  Scenario: A guest who dies before the Divine Dragon victory can continue the story
    Given both players joined the Divine Dragon encounter
    When the guest is dead at victory and the host completes the fight
    Then both reach the intended Ashina Castle story phase and can continue in Kuro's room
    And both can still advance from there after quitting and rejoining
