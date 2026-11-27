//! What the harness types on a VM's serial console (docs/11 section 6,
//! D-W-9). A script is a list of steps; each waits for a line of the log
//! and then types its text. This module decides what to type and when; the
//! typing itself is in `follow`.

/// One step of a script.
pub struct Step {
    /// The start of the line the step waits for. Only the lines after the
    /// one that released the step before count, so a line that comes twice
    /// in a run can release two steps.
    pub after: &'static str,
    /// What is typed then, without the line end. `{}` stands for the value
    /// of `key=` in the line that came.
    pub text: &'static str,
    pub key: Option<&'static str>,
}

/// A step that types the same text in every run.
pub const fn step(after: &'static str, text: &'static str) -> Step {
    Step { after, text, key: None }
}

/// A script while it runs.
pub struct Runner<'a> {
    steps: &'a [Step],
    /// The step that waits.
    next: usize,
    /// The first line that step looks at.
    from: usize,
}

impl<'a> Runner<'a> {
    pub fn new(steps: &'a [Step]) -> Runner<'a> {
        Runner { steps, next: 0, from: 0 }
    }

    /// What to type now that `lines` are there: the text of every step whose
    /// line has come since the last look, in order. A line that lacks the
    /// field a step takes from it fails the script.
    pub fn advance(&mut self, lines: &[String]) -> Result<Vec<String>, String> {
        let mut typed = Vec::new();
        while let Some(step) = self.steps.get(self.next) {
            let Some(offset) = lines.iter().skip(self.from).position(|line| line.starts_with(step.after)) else {
                break;
            };
            let line = &lines[self.from + offset];
            typed.push(match step.key {
                None => step.text.to_string(),
                Some(key) => {
                    let start = format!("{key}=");
                    let value = line
                        .split(' ')
                        .find_map(|word| word.strip_prefix(start.as_str()))
                        .ok_or_else(|| format!("the script needs a field, and there is no `{start}` in: {line}"))?;
                    step.text.replace("{}", value)
                }
            });
            self.from += offset + 1;
            self.next += 1;
        }
        Ok(typed)
    }

    /// The start of the line the script waits for; `None` when every step
    /// has typed its text.
    pub fn waits_for(&self) -> Option<&'static str> {
        self.steps.get(self.next).map(|step| step.after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|line| line.to_string()).collect()
    }

    const ASK: &str = "SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=";
    const TWO: [Step; 2] = [step(ASK, "grant"), step(ASK, "deny")];

    #[test]
    fn a_step_types_its_text_once_when_its_line_has_come() {
        let mut runner = Runner::new(&TWO);
        assert_eq!(runner.waits_for(), Some(ASK));
        assert_eq!(runner.advance(&lines(&["SK:KERNEL:INIT pid=1"])), Ok(vec![]));
        let log = lines(&["SK:KERNEL:INIT pid=1", "SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=1 pid=5"]);
        assert_eq!(runner.advance(&log), Ok(vec!["grant".to_string()]));
        assert_eq!(runner.advance(&log), Ok(vec![]));
    }

    #[test]
    fn a_step_looks_only_at_the_lines_after_the_one_that_released_the_step_before() {
        let mut runner = Runner::new(&TWO);
        let mut log = lines(&["SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=1 pid=5"]);
        assert_eq!(runner.advance(&log), Ok(vec!["grant".to_string()]));
        log.push("SK:APP:OUT pid=4 name=ticker | tick 3".to_string());
        assert_eq!(runner.advance(&log), Ok(vec![]));
        assert_eq!(runner.waits_for(), Some(ASK));
        log.push("SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=2 pid=5".to_string());
        assert_eq!(runner.advance(&log), Ok(vec!["deny".to_string()]));
        assert_eq!(runner.waits_for(), None);
        assert_eq!(runner.advance(&log), Ok(vec![]));
    }

    #[test]
    fn steps_whose_lines_came_together_are_typed_in_order() {
        let mut runner = Runner::new(&TWO);
        let log = lines(&[
            "SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=1 pid=5",
            "SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=2 pid=5",
        ]);
        assert_eq!(runner.advance(&log), Ok(vec!["grant".to_string(), "deny".to_string()]));
        assert_eq!(runner.waits_for(), None);
    }

    #[test]
    fn a_line_that_only_holds_the_text_somewhere_does_not_release_a_step() {
        let mut runner = Runner::new(&TWO);
        let log = lines(&["SK:APP:OUT pid=5 name=notes | x SK:APP:OUT pid=3 name=shell | SK:SHELL:ASK id=1"]);
        assert_eq!(runner.advance(&log), Ok(vec![]));
    }

    const REVOKE: [Step; 1] =
        [Step { after: "SK:APP:OUT pid=3 name=shell | SK:SHELL:GRANT ", text: "revoke {}", key: Some("id") }];

    #[test]
    fn a_text_can_take_a_field_of_the_line_that_came() {
        let mut runner = Runner::new(&REVOKE);
        let log = lines(&[
            "SK:APP:OUT pid=3 name=shell | SK:SHELL:GRANTS count=1",
            "SK:APP:OUT pid=3 name=shell | SK:SHELL:GRANT id=12 pid=5 path=\"/docs/welcome.txt\"",
        ]);
        assert_eq!(runner.advance(&log), Ok(vec!["revoke 12".to_string()]));
    }

    #[test]
    fn a_line_without_the_field_fails_the_script() {
        let mut runner = Runner::new(&REVOKE);
        let log = lines(&["SK:APP:OUT pid=3 name=shell | SK:SHELL:GRANT pid=5 path=\"/docs/welcome.txt\""]);
        let failed = runner.advance(&log).unwrap_err();
        assert!(failed.contains("no `id=`"), "{failed}");
    }
}
