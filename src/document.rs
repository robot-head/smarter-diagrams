//! Versioned immutable compiler snapshots. Failed transactions never modify history.
use crate::{
    Diagram, Error, compile_cached,
    edit::{self, DiagramEditOp, Placement, TextPatch},
    layout::{LayoutOptions, Viewport, viewport::Candidates},
    model, syntax,
};
use std::sync::Arc;
#[derive(Debug, Clone)]
pub struct Document {
    current: Arc<Diagram>,
    undo: Vec<Arc<Diagram>>,
    redo: Vec<Arc<Diagram>>,
    revision: u64,
    options: LayoutOptions,
    choices: Candidates,
    #[cfg(feature = "verification")]
    policies: Vec<VerificationPolicy>,
    #[cfg(feature = "verification")]
    checks: Vec<crate::formal::NamedCheck>,
}
impl Document {
    pub fn new(source: &str) -> Result<Self, Error> {
        Self::with_options(source, LayoutOptions::default())
    }
    pub fn with_options(source: &str, options: LayoutOptions) -> Result<Self, Error> {
        let mut choices = Candidates::default();
        let current = Arc::new(compile_cached(source, &options, None, &mut choices)?);
        Ok(Self {
            current,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            options,
            choices,
            #[cfg(feature = "verification")]
            policies: Vec::new(),
            #[cfg(feature = "verification")]
            checks: Vec::new(),
        })
    }
    pub fn snapshot(&self) -> Arc<Diagram> {
        self.current.clone()
    }
    pub fn source(&self) -> &str {
        &self.current.parse.source
    }
    /// The layout settings shared by all snapshots and progressive views.
    pub fn options(&self) -> &LayoutOptions {
        &self.options
    }
    /// Re-evaluate the fitted arrangements for this snapshot. Resizing
    /// changes neither the source revision nor undo/redo history. Returns
    /// true if the renderer needs new geometry in addition to a camera fit.
    pub fn set_viewport(&mut self, view: Viewport) -> Result<bool, Error> {
        view.validate()?;
        if self.options.viewport == Some(view) {
            return Ok(false);
        }
        let previous = self.options.viewport.replace(view);
        let next = self.choices.resize(
            &self.current.scene,
            &self.options,
            &self.current.layout,
            previous,
        );
        if let Some(layout) = next {
            Arc::make_mut(&mut self.current).layout = layout;
            return Ok(true);
        }
        Arc::make_mut(&mut self.current).layout.cache_config =
            crate::layout::query_config(&self.current.scene, &self.options);
        Ok(false)
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Begin a source-preserving canvas gesture. Only valid candidates can commit.
    pub fn begin_drag(&self) -> Result<crate::DragSession, Error> {
        crate::DragSession::new(self.current.clone(), self.revision, self.options.clone())
    }
    /// Save precisely the candidate shown during the gesture, with one undo step.
    pub fn commit_drag(&mut self, gesture: &crate::DragSession) -> Result<(), Error> {
        self.check_revision(gesture.revision)?;
        if !Arc::ptr_eq(&self.current, &gesture.baseline) {
            return Err(Error::Edit(
                "drag belongs to a different document snapshot".into(),
            ));
        }
        gesture.settle()?;
        if Arc::ptr_eq(&gesture.prepared, &self.current)
            || gesture.prepared.parse.source == self.current.parse.source
                && gesture.prepared.to_svg() == self.current.to_svg()
        {
            return Ok(());
        }
        self.commit((*gesture.prepared).clone(), Candidates::default())
    }
    fn commit(&mut self, next: Diagram, choices: Candidates) -> Result<(), Error> {
        #[cfg(feature = "verification")]
        let checks = self.run_verifiers(&next.scene)?;
        self.undo.push(self.current.clone());
        self.choices = choices;
        self.current = Arc::new(next);
        self.redo.clear();
        self.revision += 1;
        #[cfg(feature = "verification")]
        {
            self.checks = checks;
        }
        Ok(())
    }
    pub fn edit(
        &mut self,
        expected_revision: u64,
        ops: &[DiagramEditOp],
        placement: Placement,
    ) -> Result<(), Error> {
        self.check_revision(expected_revision)?;
        let next = edit::apply_ops_in(
            self.source(),
            ops,
            placement,
            self.options.variant.as_deref(),
        )?;
        if next.source == self.source() {
            return Ok(());
        }
        let mut choices = Candidates::default();
        let diagram = compile_cached(
            &next.source,
            &self.options,
            Some(&self.current.layout),
            &mut choices,
        )?;
        self.commit(diagram, choices)
    }
    pub fn patch(&mut self, expected_revision: u64, patches: &[TextPatch]) -> Result<(), Error> {
        self.check_revision(expected_revision)?;
        let source = edit::apply_patches(self.source(), patches)?;
        if source == self.source() {
            return Ok(());
        }
        let parse = if patches.len() == 1 {
            let p = &patches[0];
            self.current
                .parse
                .reparse_applied(p.delete_range, &p.insert_text, source)
        } else {
            syntax::parse(&source)
        };
        let (scene, leaf_edit) = if let [patch] = patches {
            model::lower_incremental(
                &parse,
                &self.current.parse,
                &self.current.scene,
                patch.delete_range,
                &patch.insert_text,
            )
        } else {
            (model::lower(&parse), None)
        };
        let errors: Vec<_> = scene
            .diagnostics
            .iter()
            .filter(|d| d.severity == model::Severity::Error)
            .cloned()
            .collect();
        if !errors.is_empty() {
            return Err(Error::Diagnostics(errors));
        }
        let mut choices = Candidates::default();
        let layout = match leaf_edit.and_then(|index| {
            crate::layout::relayout_leaf(&scene, &self.options, &self.current.layout, index)
        }) {
            Some(local) => local,
            None => crate::layout::layout_with_cache(
                &scene,
                &self.options,
                Some(&self.current.layout),
                &mut choices,
            )?,
        };
        self.commit(
            Diagram {
                parse,
                scene,
                layout,
            },
            choices,
        )
    }
    fn check_revision(&self, revision: u64) -> Result<(), Error> {
        if revision != self.revision {
            Err(Error::Edit(format!(
                "stale revision {revision}; current revision is {}",
                self.revision
            )))
        } else {
            Ok(())
        }
    }
    pub fn undo(&mut self) -> bool {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(self.current.clone());
            self.current = previous;
            self.choices = Candidates::default();
            self.revision += 1;
            #[cfg(feature = "verification")]
            {
                self.checks = self.run_verifiers(&self.current.scene).unwrap_or_default();
            }
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.current.clone());
            self.current = next;
            self.choices = Candidates::default();
            self.revision += 1;
            #[cfg(feature = "verification")]
            {
                self.checks = self.run_verifiers(&self.current.scene).unwrap_or_default();
            }
            true
        } else {
            false
        }
    }
}

#[cfg(feature = "verification")]
#[derive(Debug, Clone)]
pub struct VerificationPolicy {
    pub zone: String,
    pub system: crate::formal::TransitionSystem,
    pub horizon: usize,
}
#[cfg(feature = "verification")]
impl Document {
    pub fn verify_continuously(
        &mut self,
        policy: VerificationPolicy,
    ) -> Result<&[crate::formal::NamedCheck], Error> {
        if !self.current.scene.zones.iter().any(|z| z.id == policy.zone) {
            return Err(Error::Edit("unknown verification zone".into()));
        }
        // Registering a second zone must retain the first zone's checks.
        // Evaluate with the same edge filter used on edits, and commit the
        // replacement policy only after the entire set succeeds.
        let mut policies = self.policies.clone();
        if let Some(old) = policies.iter_mut().find(|p| p.zone == policy.zone) {
            *old = policy;
        } else {
            policies.push(policy);
        }
        let checks = Self::verify_policies(&self.current.scene, &policies)?;
        self.policies = policies;
        self.checks = checks;
        Ok(&self.checks)
    }
    pub fn verification_results(&self) -> &[crate::formal::NamedCheck] {
        &self.checks
    }
    fn run_verifiers(
        &self,
        scene: &crate::model::SceneGraph,
    ) -> Result<Vec<crate::formal::NamedCheck>, Error> {
        Self::verify_policies(scene, &self.policies)
    }
    fn verify_policies(
        scene: &crate::model::SceneGraph,
        policies: &[VerificationPolicy],
    ) -> Result<Vec<crate::formal::NamedCheck>, Error> {
        let mut results = Vec::new();
        for policy in policies {
            if !scene.zones.iter().any(|z| z.id == policy.zone) {
                continue;
            }
            let mut system = policy.system.clone();
            system
                .transitions
                .retain(|t| t.edge.as_ref().is_none_or(|id| scene.edge(id).is_some()));
            results.extend(crate::formal::check_zone(
                scene,
                &policy.zone,
                &system,
                policy.horizon,
            )?);
        }
        Ok(results)
    }
}
